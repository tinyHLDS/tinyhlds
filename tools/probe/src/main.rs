//! Headless test client for a Counter-Strike 1.6 server.
//!
//!   probe join --server 127.0.0.1:27015 --script walk.ron --out t.json --delta-lst delta.lst [--weather]
//!   probe replay --server 127.0.0.1:27015 --play play.json --out t.json --delta-lst delta.lst
//!   probe swarm N --server ADDR [--seconds S] [--updaterate 100] [--cmdrate 100]
//!
//! `--delta-lst` defaults to the TINYHLDS_PROBE_DELTA_LST environment variable.

mod consistency;
mod mapcrc;
mod play;
mod proto;
mod script;
mod session;
mod split;
mod swarm;
mod transcript;

use std::fs;
use std::net::SocketAddr;
use std::process::ExitCode;

use play::PlayFile;
use script::Script;
use session::{Outcome, Session};

fn usage() -> ExitCode {
    eprintln!(
        "usage: probe join --server ADDR --script FILE.ron --out FILE.json [--delta-lst FILE] [--source IP] [--weather]"
    );
    eprintln!("       probe replay --server ADDR --play FILE.json --out FILE.json [--delta-lst FILE] [--source IP]");
    eprintln!("       probe swarm N --server ADDR [--seconds S] [--updaterate R] [--cmdrate R] [--delta-lst FILE] [--fire] [--logos]");
    ExitCode::from(2)
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

/// The local address `probe join` sends from: `--source IP` on an ephemeral port, else the
/// loopback. The server keys a challenge by address, so clients that join together need
/// different sources.
fn source_ip(args: &[String]) -> Result<std::net::IpAddr, String> {
    match flag(args, "--source") {
        None => Ok(std::net::IpAddr::from([127, 0, 0, 1])),
        Some(s) => s.parse().map_err(|e| format!("bad --source: {e}")),
    }
}

/// The client of `--server`, `--source` and delta.lst, before its handshake.
fn session(args: &[String], server: &str, lst_path: &str) -> Result<Session, String> {
    let addr: SocketAddr = server.parse().map_err(|e| format!("bad --server: {e}"))?;
    let lst = fs::read_to_string(lst_path).map_err(|e| format!("delta.lst {lst_path}: {e}"))?;
    let lst_dir = std::path::Path::new(lst_path).parent();
    let source = SocketAddr::new(source_ip(args)?, 0);
    Session::bind(
        source,
        addr,
        &lst,
        lst_dir.map(Into::into).unwrap_or_default(),
    )
}

/// `probe join` and `probe replay`: one client that runs `run` and writes its transcript.
fn client(
    args: &[String],
    input: &str,
    run: impl FnOnce(Session, &str) -> Result<Outcome, String>,
) -> ExitCode {
    let (Some(server), Some(input_path), Some(out)) = (
        flag(args, "--server"),
        flag(args, input),
        flag(args, "--out"),
    ) else {
        return usage();
    };
    let lst_path =
        flag(args, "--delta-lst").or_else(|| std::env::var("TINYHLDS_PROBE_DELTA_LST").ok());
    let Some(lst_path) = lst_path else {
        eprintln!("probe: need --delta-lst or TINYHLDS_PROBE_DELTA_LST");
        return ExitCode::from(2);
    };
    let outcome = session(args, &server, &lst_path).and_then(|s| {
        let text = fs::read_to_string(&input_path).map_err(|e| format!("{input_path}: {e}"))?;
        run(s, &text)
    });
    let outcome = match outcome {
        Ok(o) => o,
        Err(e) => {
            eprintln!("probe: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = fs::write(&out, outcome.transcript.to_json()) {
        eprintln!("probe: write {out}: {e}");
        return ExitCode::FAILURE;
    }
    println!(
        "probe: spawned={} delta_frames={} events={}",
        outcome.spawned,
        outcome.delta_frames,
        outcome.transcript.events.len()
    );
    match &outcome.error {
        Some(e) => {
            println!("probe: error: {e}");
            ExitCode::FAILURE
        }
        None => ExitCode::SUCCESS,
    }
}

/// `probe swarm N`: N clients from one thread, each from its own loopback source.
/// Exits nonzero if a client failed to sign on or was disconnected.
fn swarm_cmd(args: &[String]) -> ExitCode {
    let Some(clients) = args.first().and_then(|n| n.parse::<usize>().ok()) else {
        return usage();
    };
    let Some(server) = flag(args, "--server") else {
        return usage();
    };
    let number = |name: &str, default: u64| -> Result<u64, String> {
        match flag(args, name) {
            Some(v) => v.parse().map_err(|_| format!("bad {name} {v}")),
            None => Ok(default),
        }
    };
    let (seconds, updaterate, cmdrate) = match (
        number("--seconds", 60),
        number("--updaterate", 100),
        number("--cmdrate", 100),
    ) {
        (Ok(s), Ok(u), Ok(c)) => (s, u, c),
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
            eprintln!("probe swarm: {e}");
            return ExitCode::from(2);
        }
    };
    let server: SocketAddr = match server.parse() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("probe swarm: bad --server: {e}");
            return ExitCode::from(2);
        }
    };
    let lst_path =
        flag(args, "--delta-lst").or_else(|| std::env::var("TINYHLDS_PROBE_DELTA_LST").ok());
    let Some(lst_path) = lst_path else {
        eprintln!("probe swarm: need --delta-lst or TINYHLDS_PROBE_DELTA_LST");
        return ExitCode::from(2);
    };
    let lst_text = match fs::read_to_string(&lst_path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("probe swarm: delta.lst {lst_path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let game_dir = std::path::Path::new(&lst_path)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default();
    let cfg = swarm::Config {
        clients,
        server,
        seconds,
        updaterate: updaterate as u32,
        cmdrate: cmdrate as u32,
        lst_text,
        game_dir,
        fire: args.iter().any(|a| a == "--fire"),
        logos: args.iter().any(|a| a == "--logos"),
    };
    match swarm::run(&cfg) {
        Ok(report) => {
            report.print();
            if report.ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            eprintln!("probe swarm: {e}");
            ExitCode::from(2)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("join") => client(&args[1..], "--script", |s, text| {
            let mut script = Script::parse(text)?;
            script.weather = args.iter().any(|a| a == "--weather");
            Ok(s.run(&script))
        }),
        Some("replay") => client(&args[1..], "--play", |s, text| {
            PlayFile::parse(text).map(|file| s.replay(&file))
        }),
        Some("swarm") => swarm_cmd(&args[1..]),
        _ => usage(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_source_defaults_to_loopback_and_takes_the_flag() {
        assert_eq!(
            source_ip(&args(&["--server", "x"])),
            Ok(std::net::IpAddr::from([127, 0, 0, 1]))
        );
        assert_eq!(
            source_ip(&args(&["--source", "127.0.0.4"])),
            Ok(std::net::IpAddr::from([127, 0, 0, 4]))
        );
        assert!(source_ip(&args(&["--source", "not-an-ip"])).is_err());
    }
}
