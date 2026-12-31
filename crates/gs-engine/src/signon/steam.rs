//! The server's side of the session with Steam (`steam.toml`). Every call to Steam runs on the
//! thread of [`Worker`]; here the frame only sends it requests and acts on its answers. Without
//! the file, with `enabled = false` or with `sv_lan 1` there is no thread and nothing changes.

use gs_proto::text::Text as _;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Instant;

use gs_steam::{Config, Details, Event, Session, Verdict, Worker};

use super::*;
use crate::connectionless::{LiveInfo, LiveSteam};

pub(crate) const CONFIG: &str = "addons/th/configs/steam.toml";
/// Connects that may wait for Steam's answer at once; more are dropped, and sent again.
const PENDING_MAX: usize = 32;
/// The seconds one waits.
const PENDING_SECONDS: f64 = 15.0;
/// The seconds between two reports to Steam of what the server is.
const DETAILS_SECONDS: f64 = 1.0;
/// The game's description, as Steam shows it.
const DESCRIPTION: &str = "Counter-Strike";
/// What a client reads whose ticket Steam does not take.
pub(super) const REFUSED: &str = "STEAM validation rejected\n";

/// The start options of the command line. They win over `steam.toml`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SteamStart {
    /// `-insecure`: do not ask for VAC secure mode.
    pub insecure: bool,
    /// `-sport`: the port Steam is told it may use.
    pub port: Option<u16>,
    /// `-nomaster`: no heartbeats, and no entry in the server list.
    pub nomaster: bool,
}

/// What Steam has to say about the ticket of a `connect`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Asked {
    /// The answer is awaited: the `connect` gets no reply now.
    Wait,
    /// There is no session to ask, or no ticket of a size to ask about.
    NoSession,
    Accepted(u64),
    Refused,
}

/// A `connect` that waits for the answer about its ticket.
struct Pending {
    token: u64,
    from: SocketAddrV4,
    packet: Vec<u8>,
    until: f64,
}

/// The universe of the server's id, its top byte. An id not yet given has none.
fn universe_text(id: u64) -> &'static str {
    match id >> 56 {
        1 => "",
        2 => "(beta)",
        3 => "(internal)",
        _ => "(u)",
    }
}

#[derive(Default)]
pub(super) struct Steam {
    config: Config,
    start: SteamStart,
    pub(super) worker: Option<Worker>,
    /// The session that was asked for.
    session: Option<Session>,
    /// It could not start.
    failed: bool,
    /// The console has been told of `-nomaster`.
    said_nomaster: bool,
    /// The console has been told that VAC is off, for the server that runs without Steam.
    /// Tests that read the console set it to keep the line out.
    pub(super) said_vac_off: bool,
    /// The settings changed.
    changed: bool,
    /// The server's id, whether it is secure, and whether it is connected.
    state: (u64, bool, bool),
    pending: Vec<Pending>,
    /// The answer for the connect that runs again now.
    answer: Option<(SocketAddrV4, Verdict)>,
    /// Each slot's connection and the id Steam has a session for, 0 for none.
    held: [(u32, u64); MAX_CLIENTS],
    token: u64,
    next_details: f64,
    /// The cvar generation and map of the key values Steam has.
    rules_sent: Option<(u64, u32)>,
}

impl Steam {
    /// Reads `steam.toml` for a new map.
    pub(super) fn load(&mut self, files: &GameFs, cvars: &mut Cvars) {
        let read = files.game_path(CONFIG).map(std::fs::read_to_string);
        let (config, lines) = match read {
            Some(Ok(text)) => Config::parse(&text),
            Some(Err(error)) if error.kind() != std::io::ErrorKind::NotFound => (
                Config::default(),
                vec![format!("steam.toml: cannot be read: {error}\n")],
            ),
            _ => (Config::default(), Vec::new()),
        };
        for line in lines {
            cvars.log_mut().print(&line);
        }
        self.changed |= config != self.config;
        self.config = config;
    }

    /// Whether players' tickets go to Steam.
    fn active(&self) -> bool {
        self.session.is_some() && !self.failed
    }

    /// The `secure` of the server: Steam has said so.
    pub(super) fn secure(&self) -> bool {
        self.active() && self.state.1
    }

    /// What `status` adds after `secure` or `insecure`: the original asks whether it wants to be
    /// secure and whether it is logged on.
    pub(super) fn status_note(&self) -> &'static str {
        let wanted = self.active() && self.session.as_ref().is_some_and(|s| s.secure);
        match (wanted && !self.state.1, self.state.2) {
            (false, _) => "",
            (true, true) => "(secure mode enabled, connected to Steam3)",
            (true, false) => "(secure mode enabled, disconnected from Steam3)",
        }
    }

    /// What `status` adds after that note. Without a session the id is of the public universe, as
    /// the original gives it with sv_lan 1.
    pub(super) fn universe(&self) -> &'static str {
        if self.active() {
            universe_text(self.state.0)
        } else {
            ""
        }
    }

    pub(super) fn live(&self) -> Option<LiveSteam> {
        let worker = self.worker.as_ref().filter(|_| self.active())?;
        Some(LiveSteam {
            id: self.state.0,
            secure: self.state.1,
            packets: worker.packets(),
        })
    }

    fn end_player(&self, id: u64) {
        if let Some(worker) = self.worker.as_ref().filter(|_| id != 0) {
            worker.disconnect(id);
        }
    }

    /// The player of `slot`, under `gen`, is the one Steam knows as `id`.
    pub(super) fn hold(&mut self, slot: usize, gen: u32, id: u64) {
        let (_, old) = std::mem::replace(&mut self.held[slot], (gen, id));
        if old != 0 && old != id {
            self.end_player(old);
        }
    }

    /// Ends the session of the player in `slot`.
    pub(super) fn release(&mut self, slot: usize) {
        let (_, id) = std::mem::take(&mut self.held[slot]);
        self.end_player(id);
    }

    #[cfg(test)]
    pub(super) fn die(&self) {
        self.worker.as_ref().expect("a worker").die();
    }

    fn holds(&self, id: u64) -> bool {
        self.held.iter().any(|&(_, held)| held == id)
    }
}

impl<G: GameDll + GameView> SignonServer<G> {
    /// Takes the start options of the command line, before the first frame.
    pub fn with_steam_start(mut self, start: SteamStart) -> Self {
        self.steam.start = start;
        self
    }

    /// Ends the sessions of the players who have left.
    pub(super) fn steam_sweep(&mut self) {
        for slot in 0..MAX_CLIENTS {
            let (gen, id) = self.steam.held[slot];
            let client = self.clients.get(slot).and_then(Option::as_ref);
            if id != 0 && client.is_none_or(|c| c.gen != gen) {
                self.steam.release(slot);
            }
        }
    }

    /// Host_ShutdownServer: the session ends with the map, and the next one logs on anew.
    pub(super) fn steam_shutdown(&mut self) {
        self.steam_sweep();
        self.steam.pending.clear();
        self.steam.said_vac_off = false;
        self.steam_stop();
    }

    fn steam_stop(&mut self) {
        if self.steam.session.take().is_some() {
            if let Some(worker) = &self.steam.worker {
                worker.stop_session();
            }
        }
        self.steam.state = (0, false, false);
        self.steam.held = [(0, 0); MAX_CLIENTS];
    }

    /// Starts, restarts or ends the session as the settings and sv_lan say.
    fn steam_sync(&mut self) {
        // The original says it when the first map's activation makes its Steam server, with or
        // without sv_lan. This server is that map's.
        if self.steam.start.nomaster && !std::mem::replace(&mut self.steam.said_nomaster, true) {
            self.cvars
                .log_mut()
                .print("Master server communication disabled.\n");
        }
        let wanted = self.steam.config.enabled
            && !self.steam_lan
            && self.cvars.float(CvarRef::Name("sv_lan")) == 0.0;
        if !wanted {
            // The answer of OnGSPolicyResponse, without a session.
            if !std::mem::replace(&mut self.steam.said_vac_off, true) {
                self.cvars.log_mut().print("   VAC secure mode disabled.\n");
            }
            if self.steam.session.is_some() {
                self.steam_stop();
                self.steam.pending.clear();
                self.send_live();
            }
            return;
        }
        if self.steam.session.is_some() && !self.steam.changed {
            return;
        }
        self.steam.changed = false;
        let session = self.steam_session();
        if self.steam.session.as_ref() == Some(&session) {
            return;
        }
        if self.steam.worker.is_none() {
            self.steam.worker = Worker::start();
        }
        let Some(worker) = &self.steam.worker else {
            return;
        };
        worker.start_session(session.clone());
        // `list = false` of steam.toml, which only tinyhlds has.
        if !self.steam.config.list && !self.steam.start.nomaster {
            self.cvars
                .log_mut()
                .print("Master server communication disabled.\n");
        }
        self.steam.session = Some(session);
        self.steam.failed = false;
        self.steam.state = (0, false, false);
        self.steam.rules_sent = None;
        self.steam.next_details = 0.0;
    }

    fn steam_session(&self) -> Session {
        let config = &self.steam.config;
        let address = self
            .console
            .as_ref()
            .and_then(|c| read_local_address(&c.local_address))
            .and_then(|a| a.parse::<SocketAddrV4>().ok());
        let (version, product) = match &self.console {
            Some(console) => (console.version.clone(), console.product.clone()),
            None => crate::version::host_strings(&self.files),
        };
        let libraries = if config.library.is_empty() {
            gs_steam::places(self.info.fs_root.parent())
        } else {
            vec![config.library.clone().into()]
        };
        Session {
            libraries,
            ip: address.map_or(0, |a| u32::from(*a.ip())),
            game_port: address.map_or(27015, |a| a.port()),
            steam_port: self.steam.start.port.unwrap_or(config.port),
            secure: config.secure && !self.steam.start.insecure,
            list: config.list && !self.steam.start.nomaster,
            version,
            product,
            mod_dir: self.info.folder.clone(),
            description: DESCRIPTION.to_string(),
        }
    }

    /// Asks Steam about the ticket of a `connect`. The old session of a reconnect ends
    /// first, and `connect` refuses a ticket where the original does, after it has dealt
    /// with the old player.
    pub(super) fn steam_check(
        &mut self,
        from: SocketAddrV4,
        packet: &[u8],
        ticket_len: usize,
        reconnect: Option<usize>,
    ) -> Asked {
        if !self.steam.active() {
            return Asked::NoSession;
        }
        if let Some((_, verdict)) = self.steam.answer.filter(|(addr, _)| *addr == from) {
            return match verdict {
                Verdict::Accepted(id) => Asked::Accepted(id),
                Verdict::Refused => Asked::Refused,
                Verdict::Unavailable => Asked::NoSession,
            };
        }
        let waits = self.steam.pending.iter().any(|p| p.from == from);
        if waits || self.steam.pending.len() >= PENDING_MAX {
            return Asked::Wait;
        }
        // The session of the connection that this one takes over ends first, or Steam
        // would see the player twice.
        self.steam_sweep();
        if let Some(slot) = reconnect {
            self.steam.release(slot);
        }
        if ticket_len == 0 || ticket_len >= STEAM_AUTH_BUF {
            return Asked::NoSession;
        }
        let Some(worker) = &self.steam.worker else {
            return Asked::NoSession;
        };
        let ticket = &packet[packet.len() - ticket_len..];
        self.steam.token += 1;
        let token = self.steam.token;
        worker.authenticate(token, u32::from(*from.ip()), ticket.to_vec());
        self.steam.pending.push(Pending {
            token,
            from,
            packet: packet.to_vec(),
            until: self.clock.time + PENDING_SECONDS,
        });
        Asked::Wait
    }

    /// Acts on what Steam has said, and tells it what the server is. Once a frame.
    pub(super) fn run_steam(&mut self, now: Instant, out: &mut Vec<Outgoing>) {
        self.steam_sync();
        if self.steam.worker.is_none() {
            return;
        }
        self.steam_sweep();
        let time = self.clock.time;
        self.steam.pending.retain(|p| p.until > time);
        let mut kicks = Vec::new();
        let mut changed = false;
        while let Some(event) = self.steam.worker.as_ref().and_then(Worker::take) {
            if event == Event::Gone {
                self.cvars
                    .log_mut()
                    .print("Steam: its thread has stopped, running without Steam.\n");
                self.steam.worker = None;
                self.steam.failed = true;
                changed = true;
                // Nothing will answer for the tickets that wait.
                let waiting: Vec<u64> = self.steam.pending.iter().map(|p| p.token).collect();
                for token in waiting {
                    self.steam_answer(token, Verdict::Unavailable, now, out);
                    if self.bit_error.is_some() {
                        return;
                    }
                }
                continue;
            }
            // What a session that has ended still says is of no interest.
            if self.steam.session.is_none() {
                if let Event::Ticket {
                    verdict: Verdict::Accepted(id),
                    ..
                } = event
                {
                    self.steam.end_player(id);
                }
                continue;
            }
            match event {
                // Handled above.
                Event::Gone => {}
                Event::Line(line) => self.cvars.log_mut().print(&line),
                Event::Unavailable(line) => {
                    self.cvars.log_mut().print(&line);
                    self.steam.failed = true;
                    changed = true;
                }
                Event::State {
                    id,
                    secure,
                    connected,
                } => {
                    self.steam.state = (id, secure, connected);
                    changed = true;
                }
                Event::Ticket { token, verdict } => {
                    self.steam_answer(token, verdict, now, out);
                    if self.bit_error.is_some() {
                        return;
                    }
                }
                Event::Approve(id) => self.steam_approve(id, &mut kicks, out),
                Event::Deny { id, text } => self.steam_deny(id, &text, &mut kicks),
                Event::Send { data, ip, port } => out.push(Outgoing {
                    to: SocketAddrV4::new(Ipv4Addr::from(ip), port),
                    data,
                }),
            }
        }
        // One drop for each slot, whatever Steam says twice.
        kicks.sort_by_key(|kick| kick.slot);
        kicks.dedup_by_key(|kick| kick.slot);
        kicks.retain(|kick| self.clients[kick.slot].is_some());
        if let Some(error) = self.drop_kicked(kicks, out) {
            self.sys_error(error);
            return;
        }
        self.steam_sweep();
        if changed {
            self.send_live();
        }
        if self.steam.active() && time >= self.steam.next_details {
            self.steam.next_details = time + DETAILS_SECONDS;
            self.steam_details();
        }
    }

    /// Runs the `connect` again that waited for this answer.
    fn steam_answer(
        &mut self,
        token: u64,
        verdict: Verdict,
        now: Instant,
        out: &mut Vec<Outgoing>,
    ) {
        let waiting = self.steam.pending.iter().position(|p| p.token == token);
        if let Some(at) = waiting {
            let Pending { from, packet, .. } = self.steam.pending.remove(at);
            // A command may have banned the address since.
            let banned = {
                let mut filters = ipfilter::lock(&self.ip_filters);
                filters.filterban = self.cvars.float(CvarRef::Name("sv_filterban"));
                filters.filter_packet(from.ip().octets(), self.clock.time)
            };
            let data = if banned {
                ipfilter::ban_reply()
            } else {
                self.steam.answer = Some((from, verdict));
                let reply = self.connect(from, &packet, now);
                self.steam.answer = None;
                reply
            };
            if !data.is_empty() {
                out.push(Outgoing { to: from, data });
            }
        }
        // No slot took the player: the answer came late, or a later check refused.
        if let Verdict::Accepted(id) = verdict {
            if !self.steam.holds(id) {
                self.steam.end_player(id);
            }
        }
    }

    /// Steam drops the player it knows as `id`.
    pub(super) fn steam_deny(&mut self, id: u64, text: &str, kicks: &mut Vec<KickRequest>) {
        // A free slot holds no id.
        let first = (0..self.clients.len())
            .find(|&slot| self.clients[slot].is_some() && self.steam.held[slot].1 == id);
        if let Some(slot) = first {
            kicks.push(KickRequest {
                slot,
                reason: text.to_string(),
                print: None,
            });
        }
    }

    /// Steam has confirmed a player: the id counts from now on, for admins and bans.
    fn steam_approve(&mut self, id: u64, kicks: &mut Vec<KickRequest>, out: &mut Vec<Outgoing>) {
        let account = id as u32;
        for slot in 0..self.clients.len() {
            if self.steam.held[slot].1 != id || self.clients[slot].is_none() {
                continue;
            }
            self.approve_id(slot, account);
            let ent = slot as u16 + 1;
            let realtime = self.clock.time;
            let text = self.with_api(|eng, _, _| eng.player_auth_id(ent));
            let banned = crate::userban::refused(
                &self.engine_hooks,
                &mut ipfilter::lock(&self.ip_filters).users,
                &text,
                &self.cvars,
                realtime,
            );
            let twice = (0..self.clients.len()).any(|other| {
                other != slot
                    && self.clients[other].is_some()
                    && !self.infos[other].fake
                    && self.infos[other].id == self.infos[slot].id
            });
            let refusal = if banned {
                Some((
                    "You have been banned from this server\n",
                    format!("STEAM UserID {text} is in server ban list\n"),
                ))
            } else if twice {
                Some((
                    "Your UserID is already in use on this server.\n",
                    format!("STEAM UserID {text} is already\nin use on this server\n"),
                ))
            } else {
                None
            };
            match refusal {
                Some((told, reason)) => {
                    if let Some(client) = &self.clients[slot] {
                        out.push(Outgoing {
                            to: client.to,
                            data: reject(told),
                        });
                    }
                    kicks.push(KickRequest {
                        slot,
                        reason,
                        print: None,
                    });
                }
                None => {
                    let name = &self.infos[slot].ident.name;
                    let userid = self.infos[slot].ident.userid;
                    let line = format!("\"{name}<{userid}><{text}><>\" STEAM USERID validated\n");
                    self.cvars.log_line(&line.raw());
                }
            }
        }
    }

    fn steam_details(&mut self) {
        let live = LiveInfo::read(&self.cvars, &self.info.map, self.clients.len() as u8);
        let sent = (self.cvars.server_gen(), self.info.spawncount);
        let rules = (self.steam.rules_sent != Some(sent)).then(|| self.cvars.server_rules());
        self.steam.rules_sent = Some(sent);
        let players = (0..self.clients.len())
            .filter_map(|slot| {
                let id = self.steam.held[slot].1;
                let client = self.clients[slot].as_ref()?;
                (id != 0 && client.active).then(|| {
                    let name = self.infos[slot].ident.name.clone();
                    let score = self.edicts.edicts[slot + 1].v.frags as i32;
                    (id, name, score as u32)
                })
            })
            .collect();
        if let Some(worker) = &self.steam.worker {
            worker.details(Details {
                max_players: i32::from(live.visible_max_players),
                bots: self.infos.iter().filter(|info| info.fake).count() as i32,
                name: live.hostname,
                map: live.map,
                tags: live.tags,
                password: live.password,
                rules,
                players,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::universe_text;

    #[test]
    fn the_universe_of_an_id_is_named_as_steam_get_gs_universe_names_it() {
        let ids = [0x0110_0001_0000_0007, 2 << 56, 3 << 56, 0];
        assert_eq!(ids.map(universe_text), ["", "(beta)", "(internal)", "(u)"]);
    }
}
