//! The `[queries]` table of `identity.toml`, and what it needs at run time: which format a
//! server query is answered in, a limit on queries with a ban for a flood, and the fix for
//! the server browser that asks twice.
//!
//! Everything here is of a fixed size or bounded, as the addresses are whatever a packet
//! says they are. Times are seconds since the server started.

use std::net::{Ipv4Addr, SocketAddrV4};

use toml::Table;

/// Which reply `A2S_INFO` gets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Answer {
    /// The current one.
    #[default]
    Source,
    /// The one of the old engine.
    GoldSource,
    /// Both.
    Hybrid,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Queries {
    pub answer: Answer,
    pub fix_server_browser: bool,
    pub flood_limit: bool,
    /// Queries a second from one address above which it is banned.
    pub ban_rate: u32,
    /// 0 is no ban.
    pub ban_minutes: u32,
    /// Addresses that are never limited. Port 0 is any port.
    pub exceptions: Vec<(Ipv4Addr, u16)>,
}

impl Default for Queries {
    fn default() -> Self {
        Self {
            answer: Answer::Source,
            fix_server_browser: true,
            flood_limit: true,
            ban_rate: 400,
            ban_minutes: 10,
            exceptions: Vec::new(),
        }
    }
}

const MAX_EXCEPTIONS: usize = 64;

pub(crate) fn read(queries: &mut Queries, table: &Table, wrong: &mut dyn FnMut(&str, &str)) {
    for (name, value) in table {
        let key = format!("queries.{name}");
        let mut flag = |old: &mut bool| match value.as_bool() {
            Some(value) => *old = value,
            None => wrong(&key, "true or false"),
        };
        match name.as_str() {
            "fix_server_browser" => flag(&mut queries.fix_server_browser),
            "flood_limit" => flag(&mut queries.flood_limit),
            "answer" => match value.as_str() {
                Some("source") => queries.answer = Answer::Source,
                Some("goldsource") => queries.answer = Answer::GoldSource,
                Some("hybrid") => queries.answer = Answer::Hybrid,
                _ => wrong(&key, "\"source\", \"goldsource\" or \"hybrid\""),
            },
            "flood_ban_rate" => match value.as_integer() {
                Some(n @ 1..=8192) => queries.ban_rate = n as u32,
                _ => wrong(&key, "a number from 1 to 8192"),
            },
            "flood_ban_minutes" => match value.as_integer() {
                Some(n @ 0..=60) => queries.ban_minutes = n as u32,
                _ => wrong(&key, "a number from 0 to 60"),
            },
            "exceptions" => {
                let list: Option<Vec<_>> = value.as_array().and_then(|list| {
                    (list.len() <= MAX_EXCEPTIONS)
                        .then(|| list.iter().map(|v| v.as_str().and_then(address)).collect())
                        .flatten()
                });
                match list {
                    Some(list) => queries.exceptions = list,
                    None => wrong(&key, "a list of at most 64 \"ip\" or \"ip:port\""),
                }
            }
            _ => wrong(&key, "removed: there is no such setting"),
        }
    }
}

fn address(text: &str) -> Option<(Ipv4Addr, u16)> {
    match text.parse::<SocketAddrV4>() {
        Ok(address) => Some((*address.ip(), address.port())),
        Err(_) => text.parse().ok().map(|ip| (ip, 0)),
    }
}

/// How often the rates are looked at.
const CHECK: f64 = 0.25;
/// The addresses counted one by one.
const STORED: usize = 64;
/// The most queries between two checks of one address: of the ones that ask for much, and of
/// a challenge, which a player needs to join.
const LOW: u32 = 2;
const HIGH: u32 = 11;
/// A counted address's challenge is let through while its count is below this.
const HIGH_FLOOR: u32 = 9;
/// Above these, all queries share one small limit.
const MANY_ADDRESSES: u32 = STORED as u32 * 3;
const MANY_QUERIES: u32 = STORED as u32 * HIGH;
const FLOOD_LINE_EVERY: f64 = 3.0;
const MAX_BANS: usize = 1024;
/// Two queries of one address closer than this are the server browser's.
const TWICE: f64 = 0.05;
const TWICE_ADDRESSES: usize = 16;

#[derive(Clone, Copy)]
struct Count {
    ip: Ipv4Addr,
    count: u32,
}

/// The state of the limit, the bans and the server browser fix.
pub struct Guard {
    counts: [Option<Count>; STORED],
    next: usize,
    /// Addresses that found no place since the last checks.
    new_addresses: u32,
    queries: u32,
    packets: u32,
    all_share: bool,
    checked: f64,
    flood_said: f64,
    /// Each with the time it ends.
    bans: Vec<(Ipv4Addr, f64)>,
    asked: [Option<(Ipv4Addr, f64)>; TWICE_ADDRESSES],
    asked_next: usize,
    /// For the console, at most a few at a time.
    lines: Vec<String>,
}

impl Default for Guard {
    fn default() -> Self {
        Self {
            counts: [None; STORED],
            next: 0,
            new_addresses: 0,
            queries: 0,
            packets: 0,
            all_share: false,
            checked: 0.0,
            flood_said: -FLOOD_LINE_EVERY,
            bans: Vec::new(),
            asked: [None; TWICE_ADDRESSES],
            asked_next: 0,
            lines: Vec::new(),
        }
    }
}

fn excepted(settings: &Queries, from: SocketAddrV4) -> bool {
    settings
        .exceptions
        .iter()
        .any(|&(ip, port)| ip == *from.ip() && (port == 0 || port == from.port()))
}

impl Guard {
    pub fn is_banned(&self, settings: &Queries, from: SocketAddrV4, now: f64) -> bool {
        settings.flood_limit
            && self
                .bans
                .iter()
                .any(|&(ip, end)| ip == *from.ip() && now < end)
            && !excepted(settings, from)
    }

    /// Counts one query packet. False when all share a limit and it is used up.
    pub fn arrived(&mut self, settings: &Queries, now: f64) -> bool {
        if !settings.flood_limit {
            return true;
        }
        if now - self.checked >= CHECK {
            self.check(settings, now);
        }
        self.packets = self.packets.saturating_add(1);
        self.queries = self.queries.saturating_add(1);
        !self.all_share || self.queries < STORED as u32
    }

    /// Whether this address may have an answer. `join` is a challenge.
    pub fn allow(&mut self, settings: &Queries, from: SocketAddrV4, join: bool) -> bool {
        if !settings.flood_limit || self.all_share || excepted(settings, from) {
            return true;
        }
        let ip = *from.ip();
        if let Some(held) = self.counts.iter_mut().flatten().find(|c| c.ip == ip) {
            if join && held.count < HIGH_FLOOR {
                held.count = HIGH_FLOOR;
                return true;
            }
            held.count = held.count.saturating_add(1);
            return held.count <= if join { HIGH } else { LOW };
        }
        self.new_addresses = self.new_addresses.saturating_add(1);
        if self.new_addresses > STORED as u32 {
            self.share();
            return false;
        }
        self.counts[self.next % STORED] = Some(Count { ip, count: 1 });
        self.next = self.next.wrapping_add(1);
        true
    }

    /// Whether queries come from more addresses than are counted one by one.
    pub fn flooded(&self) -> bool {
        self.all_share || self.new_addresses >= STORED as u32
    }

    fn share(&mut self) {
        self.all_share = self.new_addresses > MANY_ADDRESSES || self.queries > MANY_QUERIES;
    }

    fn check(&mut self, settings: &Queries, now: f64) {
        let delta = now - self.checked;
        self.checked = now;
        for slot in &mut self.counts {
            let Some(held) = slot else { continue };
            let rate = (f64::from(held.count) / delta) as u32;
            if settings.ban_minutes != 0 && rate > settings.ban_rate {
                let end = now + f64::from(settings.ban_minutes) * 60.0;
                self.bans.retain(|&(ip, end)| now < end && ip != held.ip);
                if self.bans.len() >= MAX_BANS {
                    // The oldest makes room: all bans last equally long.
                    self.bans.remove(0);
                }
                self.bans.push((held.ip, end));
                if self.lines.len() < 4 {
                    self.lines.push(format!(
                        "identity: {} banned for {} minutes for a query flood ({rate} a second)",
                        held.ip, settings.ban_minutes
                    ));
                }
                *slot = None;
                continue;
            }
            held.count = if held.count <= LOW * 2 {
                0
            } else {
                let less = (f64::from(settings.ban_rate) * delta) as u32;
                held.count.saturating_sub(less).max(LOW / 2)
            };
        }
        self.share();
        if self.flooded() && now - self.flood_said >= FLOOD_LINE_EVERY && self.lines.len() < 4 {
            self.flood_said = now;
            self.lines.push(format!(
                "identity: query flood, {} packets a second from more than {STORED} addresses",
                (f64::from(self.packets) / delta) as u32
            ));
        }
        self.packets = 0;
        self.queries = 0;
        let kept = STORED as u32 * 3 / 4;
        self.new_addresses = if self.new_addresses <= kept {
            0
        } else {
            kept.max(self.new_addresses.saturating_sub(STORED as u32))
        };
    }

    /// Whether this address asked just before.
    pub fn asked_twice(&mut self, ip: Ipv4Addr, now: f64) -> bool {
        if let Some((_, at)) = self.asked.iter_mut().flatten().find(|(a, _)| *a == ip) {
            let twice = now - *at < TWICE;
            *at = now;
            return twice;
        }
        self.asked[self.asked_next % TWICE_ADDRESSES] = Some((ip, now));
        self.asked_next = self.asked_next.wrapping_add(1);
        false
    }

    /// What there is to say on the console.
    pub fn take_lines(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from(n: u32) -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::from(0x0a00_0000 + n), 27005)
    }

    #[test]
    fn a_flood_of_one_address_is_cut_off_and_banned() {
        let settings = Queries {
            exceptions: vec![(*from(2).ip(), 0)],
            ..Queries::default()
        };
        let mut guard = Guard::default();
        let mut answered = [0; 2];
        for i in 0..200 {
            let now = 10.0 + f64::from(i) * 0.001;
            guard.arrived(&settings, now);
            for (n, count) in [1, 2].into_iter().zip(&mut answered) {
                *count += u32::from(guard.allow(&settings, from(n), false));
            }
        }
        assert_eq!(answered, [LOW, 200]);
        assert!(!guard.is_banned(&settings, from(1), 10.2));
        guard.arrived(&settings, 10.3);
        assert!(guard.is_banned(&settings, from(1), 10.3));
        assert!(!guard.is_banned(&settings, from(2), 10.3));
        assert!(!guard.is_banned(&settings, from(1), 10.3 + 601.0));
        assert!(guard.take_lines()[0].contains("banned for 10 minutes"));
        // A challenge is let through where much else is not.
        let mut guard = Guard::default();
        assert!(guard.allow(&settings, from(3), false));
        assert!(guard.allow(&settings, from(3), false));
        assert!(!guard.allow(&settings, from(3), false));
        assert!(guard.allow(&settings, from(3), true));
    }

    #[test]
    fn a_flood_of_many_addresses_stays_bounded() {
        let settings = Queries::default();
        let mut guard = Guard::default();
        let mut answered = 0;
        for n in 0..100_000 {
            let now = f64::from(n) * 0.000_01;
            if guard.arrived(&settings, now) {
                answered += u32::from(guard.allow(&settings, from(n), false));
            }
            assert!(guard.bans.len() <= MAX_BANS);
        }
        // Four checks: each lets a table of new ones and a shared limit through.
        assert!(answered <= 1500, "{answered}");
        assert!(guard.flooded());
    }

    #[test]
    fn the_second_of_two_close_queries_is_told_apart() {
        let mut guard = Guard::default();
        let ip = *from(1).ip();
        assert!(!guard.asked_twice(ip, 1.0));
        assert!(guard.asked_twice(ip, 1.01));
        assert!(!guard.asked_twice(ip, 2.0));
    }
}
