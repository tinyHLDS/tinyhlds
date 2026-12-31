//! `probe swarm N`: N clients driven from one thread. Client i sends from
//! 127.0.0.(2+i), so the server's per-address limits do not trip. Linux routes all of
//! 127/8 to lo, so no address setup is needed.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use crate::script::{default_rate, Logo, Move, Script, UserInfo};
use crate::session::{Flow, LinkStats, Play, Session};

/// `usercmd_t.buttons` for the primary attack.
const IN_ATTACK: u16 = 1;

/// The largest swarm: one loopback source per client, 127.0.0.2 to 127.0.0.254.
pub const MAX_CLIENTS: usize = 253;

/// What a swarm needs to run.
pub struct Config {
    pub clients: usize,
    pub server: SocketAddr,
    pub seconds: u64,
    pub updaterate: u32,
    pub cmdrate: u32,
    /// The delta.lst text, and the game directory that holds the map files.
    pub lst_text: String,
    pub game_dir: PathBuf,
    /// Each client alternates a usercmd with IN_ATTACK and one without (a semi-automatic
    /// glock fires once per press), with the default aim.
    pub fire: bool,
    /// Each client has a logo of its own and downloads those of the others.
    pub logos: bool,
}

/// Usercmds per client with `--fire`: about a minute at the default cmdrate.
const FIRE_CMDS: usize = 6000;

/// One client's result.
#[derive(Debug, Clone)]
pub struct Row {
    pub index: usize,
    pub source: Ipv4Addr,
    /// The client reached the game (signon finished and entities arrived).
    pub signon: bool,
    /// Why the client stopped early, or failed to sign on.
    pub error: Option<String>,
    /// The server's disconnect reason, if it dropped the client.
    pub disconnect: Option<String>,
    pub link: LinkStats,
}

pub struct Report {
    pub rows: Vec<Row>,
    pub elapsed: Duration,
}

impl Report {
    /// Clients that did not sign on, or stopped with an error.
    pub fn failed(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| !r.signon || r.error.is_some())
            .count()
    }

    pub fn disconnected(&self) -> usize {
        self.rows.iter().filter(|r| r.disconnect.is_some()).count()
    }

    /// True when every client signed on and none was disconnected.
    pub fn ok(&self) -> bool {
        self.failed() == 0 && self.disconnected() == 0
    }

    /// Prints one line per client and a total.
    pub fn print(&self) {
        for r in &self.rows {
            let signon = match (&r.error, r.signon) {
                (Some(e), _) => format!("FAILED: {e}"),
                (None, true) => "ok".to_string(),
                (None, false) => "FAILED: not in game".to_string(),
            };
            let disconnect = r.disconnect.as_deref().unwrap_or("none");
            println!(
                "client {:02} {} signon {signon}, packets in {}, bytes in {}, drops {}, disconnect {disconnect}",
                r.index, r.source, r.link.packets_in, r.link.bytes_in, r.link.drops
            );
        }
        let mut total = LinkStats::default();
        for r in &self.rows {
            total.packets_in += r.link.packets_in;
            total.bytes_in += r.link.bytes_in;
            total.drops += r.link.drops;
        }
        println!(
            "swarm: clients={} signon_ok={} failed={} disconnected={} packets_in={} bytes_in={} drops={} elapsed={:.1}s",
            self.rows.len(),
            self.rows.len() - self.failed(),
            self.failed(),
            self.disconnected(),
            total.packets_in,
            total.bytes_in,
            total.drops,
            self.elapsed.as_secs_f64()
        );
    }
}

/// The loopback source of client `index`: 127.0.0.(2+index).
pub fn source_ip(index: usize) -> Ipv4Addr {
    Ipv4Addr::new(127, 0, 0, 2 + index as u8)
}

/// The script a swarm client runs: join a team and a class, then send idle usercmds
/// at the cmdrate, as a player does while standing still.
fn client_script(index: usize, cfg: &Config) -> Script {
    let msec = (1000 / cfg.cmdrate.max(1)).clamp(1, 255) as u8;
    let moves = if cfg.fire {
        (0..FIRE_CMDS)
            .map(|i| Move {
                cmds: 1,
                msec,
                forward: 0.0,
                side: 0.0,
                yaw: 0.0,
                pitch: 0.0,
                up: 0.0,
                buttons: if i % 2 == 0 { IN_ATTACK } else { 0 },
                impulse: 0,
            })
            .collect()
    } else {
        Vec::new()
    };
    Script {
        userinfo: UserInfo {
            name: format!("swarm{index:02}"),
            cl_updaterate: cfg.updaterate,
            cl_cmdrate: cfg.cmdrate,
            cl_lc: 1,
            cl_lw: 1,
            rate: default_rate(),
        },
        lockstep: false,
        jointeam: Some(5),
        joinclass: Some(1),
        moves,
        say: Vec::new(),
        end_area: None,
        rcon: None,
        deadline_secs: None,
        logo: cfg.logos.then_some(Logo {
            colour: index as u8,
            again: false,
        }),
        weather: false,
    }
}

/// A client that is still in the run.
struct Live {
    index: usize,
    script: Script,
    session: Session,
    play: Play,
}

/// Runs the swarm for `cfg.seconds`, or until every client has stopped.
pub fn run(cfg: &Config) -> Result<Report, String> {
    if cfg.clients == 0 || cfg.clients > MAX_CLIENTS {
        return Err(format!("swarm takes 1 to {MAX_CLIENTS} clients"));
    }
    let started = Instant::now();
    let mut rows = Vec::new();
    let mut live: Vec<Live> = Vec::new();
    for index in 0..cfg.clients {
        let script = client_script(index, cfg);
        match start(cfg, index, &script) {
            Ok((session, play)) => live.push(Live {
                index,
                script,
                session,
                play,
            }),
            Err(error) => rows.push(Row {
                index,
                source: source_ip(index),
                signon: false,
                error: Some(error),
                disconnect: None,
                link: LinkStats::default(),
            }),
        }
    }
    let end = started + Duration::from_secs(cfg.seconds);
    while Instant::now() < end && !live.is_empty() {
        let mut i = 0;
        while i < live.len() {
            let lane = &mut live[i];
            let retire = match lane.session.step(&lane.script, &mut lane.play) {
                Err(e) => Some(Some(e)),
                Ok(Flow::Done) => Some(None),
                Ok(Flow::Continue) if lane.session.disconnected().is_some() => Some(None),
                Ok(Flow::Continue) => None,
            };
            match retire {
                Some(error) => {
                    let lane = live.swap_remove(i);
                    rows.push(finish(lane, error));
                }
                None => i += 1,
            }
        }
        thread::sleep(Duration::from_millis(1));
    }
    for lane in live {
        rows.push(finish(lane, None));
    }
    rows.sort_by_key(|r| r.index);
    Ok(Report {
        rows,
        elapsed: started.elapsed(),
    })
}

/// Binds client `index` to its loopback source, handshakes, and starts its signon.
fn start(cfg: &Config, index: usize, script: &Script) -> Result<(Session, Play), String> {
    let local = SocketAddr::from((source_ip(index), 0));
    let mut session =
        Session::bind(local, cfg.server, &cfg.lst_text, cfg.game_dir.clone())?.without_transcript();
    session.logo = script.logo;
    session.downloads = cfg.logos;
    session.handshake(&script.userinfo.info())?;
    let play = session.begin(script, false)?;
    session.set_nonblocking()?;
    Ok((session, play))
}

/// Closes a client and records its result. `error` is what stopped it, if anything did.
fn finish(lane: Live, error: Option<String>) -> Row {
    let row = Row {
        index: lane.index,
        source: source_ip(lane.index),
        signon: lane.session.spawned(),
        error: error.clone(),
        disconnect: lane.session.disconnected().map(str::to_string),
        link: lane.session.link(),
    };
    // Leaves the server cleanly; the outcome has nothing more for the swarm.
    let _ = lane.session.close(error);
    row
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_client_gets_its_own_loopback_source() {
        let sources: Vec<Ipv4Addr> = (0..MAX_CLIENTS).map(source_ip).collect();
        let distinct: HashSet<Ipv4Addr> = sources.iter().copied().collect();
        assert_eq!(distinct.len(), MAX_CLIENTS);
        assert_eq!(source_ip(0), Ipv4Addr::new(127, 0, 0, 2));
        assert_eq!(source_ip(31), Ipv4Addr::new(127, 0, 0, 33));
        // Never the server's own 127.0.0.1, and always inside the loopback block.
        assert!(sources
            .iter()
            .all(|a| a.octets()[..3] == [127, 0, 0] && a.octets()[3] >= 2));
    }

    #[test]
    fn a_swarm_with_no_clients_or_too_many_is_refused() {
        let cfg = Config {
            clients: MAX_CLIENTS + 1,
            server: SocketAddr::from(([127, 0, 0, 1], 27015)),
            seconds: 1,
            updaterate: 100,
            cmdrate: 100,
            lst_text: String::new(),
            game_dir: PathBuf::new(),
            fire: false,
            logos: false,
        };
        assert!(run(&cfg).is_err());
        assert!(run(&Config { clients: 0, ..cfg }).is_err());
    }

    #[test]
    fn fire_alternates_attack_and_release_and_idles_without_it() {
        let cfg = |fire| Config {
            clients: 1,
            server: SocketAddr::from(([127, 0, 0, 1], 27015)),
            seconds: 1,
            updaterate: 100,
            cmdrate: 100,
            lst_text: String::new(),
            game_dir: PathBuf::new(),
            fire,
            logos: false,
        };
        let fired = client_script(0, &cfg(true));
        assert_eq!(fired.moves.len(), FIRE_CMDS);
        assert!(fired.moves.iter().all(|m| m.cmds == 1 && m.msec == 10));
        assert!(fired
            .moves
            .iter()
            .enumerate()
            .all(|(i, m)| m.buttons == if i % 2 == 0 { IN_ATTACK } else { 0 }));
        assert!(client_script(0, &cfg(false)).moves.is_empty());
    }

    #[test]
    fn a_failed_or_disconnected_client_fails_the_report() {
        let row = |signon, error: Option<&str>, disconnect: Option<&str>| Row {
            index: 0,
            source: Ipv4Addr::new(127, 0, 0, 2),
            signon,
            error: error.map(str::to_string),
            disconnect: disconnect.map(str::to_string),
            link: LinkStats::default(),
        };
        let clean = Report {
            rows: vec![row(true, None, None)],
            elapsed: Duration::ZERO,
        };
        assert!(clean.ok());
        let not_in_game = Report {
            rows: vec![row(false, None, None)],
            elapsed: Duration::ZERO,
        };
        assert!(!not_in_game.ok());
        let dropped = Report {
            rows: vec![row(true, None, Some("Timed out"))],
            elapsed: Duration::ZERO,
        };
        assert_eq!(dropped.disconnected(), 1);
        assert!(!dropped.ok());
    }
}
