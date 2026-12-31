//! The IP filter: the addip, removeip, listip and writeip commands, and the check that
//! every connectionless datagram gets after the rate limit.
//!
//! The list is shared: the sim thread runs the commands and the net thread runs the check,
//! so both hold the same `SharedFilters`.

use gs_proto::text::Text as _;
use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddrV4;
use std::sync::{Arc, Mutex, MutexGuard};

use gs_hooks::shared_util::fmt_g;
use gs_hooks::surface::CvarRef;
use gs_proto::strtools::atof;

use crate::cmd::{Args, Env};
use crate::cvars::Cvars;
use crate::fs::GameFs;
use crate::rcon::RconLists;
use crate::svcmd::{cut_bytes, KickRequest};
use crate::userban::UserFilters;

/// MAX_IPFILTERS.
const MAX_IPFILTERS: usize = 32768;

/// One entry of the filter list (ipfilter_t). `mask` and `compare` are the octets of the
/// address as they are sent on the wire.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IpFilter {
    pub mask: [u8; 4],
    pub compare: [u8; 4],
    /// Clock time the ban ends, 0 for permanent.
    pub ban_end: f32,
    /// Minutes the ban was added for, 0 for permanent.
    pub ban_time: f32,
    /// The CIDR the text gave, None when the address alone says the same (`cidr` -1).
    pub cidr: Option<u32>,
}

impl IpFilter {
    /// True when `ip` falls under this entry.
    pub fn matches(&self, ip: [u8; 4]) -> bool {
        (0..4).all(|i| ip[i] & self.mask[i] == self.compare[i])
    }

    /// The number of leading bits of an address that count. A mask is always a prefix.
    fn prefix(&self) -> u32 {
        u32::from_be_bytes(self.mask).count_ones()
    }

    /// The clock time the entry stops counting at. A NaN ends at once, as no time is below it.
    fn end(&self) -> f64 {
        if self.compare == [255; 4] || self.ban_end == 0.0 {
            f64::INFINITY
        } else if self.ban_end.is_nan() {
            f64::NEG_INFINITY
        } else {
            f64::from(self.ban_end)
        }
    }

    /// True when `other` is no wider than this entry and lies in it.
    pub(crate) fn includes(&self, other: &IpFilter) -> bool {
        other.prefix() >= self.prefix() && self.matches(other.compare)
    }
}

/// The address with its CIDR, which is written only when it is needed.
impl std::fmt::Display for IpFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [a, b, c, d] = self.compare;
        let text = match self.cidr {
            Some(cidr) => format!("{a}.{b}.{c}.{d}/{cidr}"),
            None => format!("{a}.{b}.{c}.{d}"),
        };
        f.pad(&text)
    }
}

/// The filter list and the sv_filterban mode the sim thread last read.
///
/// The first entry that matches, from the newest one, decides. An entry is found by the length
/// of its mask and its address, so a check looks at one entry for each length, not at all.
#[derive(Debug)]
pub struct IpFilters {
    /// The entries by the number they got when they were added.
    entries: BTreeMap<u64, IpFilter>,
    /// For each length of a mask on the list, the number of the entry with an address.
    index: BTreeMap<u32, HashMap<u32, u64>>,
    next_number: u64,
    /// No entry above `clean_from` ends before `next_end`.
    clean_from: u64,
    next_end: f64,
    /// sv_filterban, copied in each tick. Read by `filter_packet`.
    pub filterban: f32,
    /// The host clock of the last frame, which the bans with an end are measured by.
    pub realtime: f64,
    /// sv_logblocks, copied in each tick.
    pub log_blocks: bool,
    /// The addresses of the packets over the rate limit that the next tick logs, at most
    /// [`BLOCKED_MAX`].
    pub blocked: Vec<SocketAddrV4>,
    /// The rcon failures and users, which the rcon commands change.
    pub rcon: RconLists,
    /// The bans by id (`userfilters`).
    pub users: UserFilters,
}

impl Default for IpFilters {
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
            index: BTreeMap::new(),
            next_number: 1,
            clean_from: 0,
            next_end: f64::INFINITY,
            // sv_filterban's default.
            filterban: 1.0,
            realtime: 0.0,
            log_blocks: false,
            blocked: Vec::new(),
            rcon: RconLists::default(),
            users: UserFilters::default(),
        }
    }
}

/// The most lines of `sv_logblocks` that one tick writes, so that a flood cannot fill memory.
pub const BLOCKED_MAX: usize = 64;

/// The filter list both threads hold.
pub type SharedFilters = Arc<Mutex<IpFilters>>;

/// Locks the list. A poisoned lock still gives the list, which holds no invariant a
/// panic could break.
pub fn lock(filters: &SharedFilters) -> MutexGuard<'_, IpFilters> {
    filters.lock().unwrap_or_else(|e| e.into_inner())
}

/// The first `prefix` bits of `ip`.
fn network(ip: u32, prefix: u32) -> u32 {
    ip & u32::MAX.checked_shl(32 - prefix).unwrap_or(0)
}

impl IpFilters {
    /// The number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entries in the order they were added.
    pub fn iter(&self) -> impl Iterator<Item = &IpFilter> {
        self.entries.values()
    }

    /// The number of the entry with the mask and address of `filter`.
    fn find(&self, filter: &IpFilter) -> Option<u64> {
        let numbers = self.index.get(&filter.prefix())?;
        numbers.get(&u32::from_be_bytes(filter.compare)).copied()
    }

    /// Sets the entry of `number`: a new one, or a new time for an old one.
    fn put(&mut self, number: u64, filter: IpFilter) {
        self.next_end = self.next_end.min(filter.end());
        let numbers = self.index.entry(filter.prefix()).or_default();
        numbers.insert(u32::from_be_bytes(filter.compare), number);
        self.entries.insert(number, filter);
    }

    fn remove(&mut self, number: u64) {
        let Some(filter) = self.entries.remove(&number) else {
            return;
        };
        if let Some(numbers) = self.index.get_mut(&filter.prefix()) {
            numbers.remove(&u32::from_be_bytes(filter.compare));
            if numbers.is_empty() {
                self.index.remove(&filter.prefix());
            }
        }
    }

    /// True when a datagram from `ip` is banned. The original walks the list from the newest entry
    /// to the first one that matches, and takes the ended entries it meets off the list.
    pub fn filter_packet(&mut self, ip: [u8; 4], realtime: f64) -> bool {
        let negative = self.filterban == 1.0;
        let ip = u32::from_be_bytes(ip);
        let first = (self.index.iter())
            .filter_map(|(&prefix, numbers)| numbers.get(&network(ip, prefix)).copied())
            .filter(|number| self.entries[number].end() > realtime)
            .max();
        let from = first.unwrap_or(0);
        if from < self.clean_from || self.next_end <= realtime {
            self.remove_ended(from, realtime);
        }
        (first.is_some()) == negative
    }

    /// Takes the ended entries with a number above `from` off the list.
    fn remove_ended(&mut self, from: u64, realtime: f64) {
        self.clean_from = from;
        self.next_end = f64::INFINITY;
        let mut ended = Vec::new();
        for (&number, filter) in self.entries.range(from + 1..) {
            if filter.end() > realtime {
                self.next_end = self.next_end.min(filter.end());
            } else {
                ended.push(number);
            }
        }
        for number in ended {
            self.remove(number);
        }
    }
}

/// The reply to a banned datagram: a print packet with one terminating NUL.
pub fn ban_reply() -> Vec<u8> {
    let mut out = vec![0xff; 4];
    out.push(108);
    out.extend_from_slice(b"You have been banned from this server.\n\0");
    out
}

/// On failure the error is the text the original function prints before it returns false.
pub fn string_to_filter(s: &str) -> Result<IpFilter, String> {
    if s.is_empty() {
        return Err("Bad filter address: empty string\n".into());
    }
    let mut expect_digit = true;
    let mut has_cidr = false;
    let mut number_count = 1usize;
    let mut num: i64 = 0;
    let mut compare = [0u8; 4];
    let mut cidr = 0u32;
    for &c in s.raw().iter() {
        if c.is_ascii_digit() {
            num = (num * 10 + i64::from(c - b'0')).min(i64::from(i32::MAX));
            if has_cidr {
                if num > 32 {
                    return Err(format!("Bad filter address: invalid CIDR, got {num}\n"));
                }
                cidr = num as u32;
            } else {
                if num > 255 {
                    return Err(format!("Bad filter address: invalid octet, got {num}\n"));
                }
                compare[number_count - 1] = num as u8;
            }
            expect_digit = false;
            continue;
        }
        // `%c` writes the one byte.
        let shown = gs_proto::text::decode(&[c]).into_owned();
        if expect_digit {
            return Err(format!(
                "Bad filter address: expected digit, but got '{shown}'\n"
            ));
        }
        if has_cidr {
            return Err(format!(
                "Bad filter address: expected end of string or digit, but got '{shown}'\n"
            ));
        }
        if number_count == 4 && c != b'/' {
            return Err(format!(
                "Bad filter address: expected slash delimiter, but got '{shown}'\n"
            ));
        }
        if number_count != 4 && c != b'.' && c != b'/' {
            return Err(format!(
                "Bad filter address: expected dot or slash delimiter, but got '{shown}'\n"
            ));
        }
        number_count += 1;
        num = 0;
        if c == b'/' {
            has_cidr = true;
        }
        expect_digit = true;
    }
    if expect_digit {
        return Err("Bad filter address: expected digit, but got end of string\n".into());
    }
    let (mask, cidr) = if has_cidr {
        let mask = cidr_to_mask(cidr);
        for (c, m) in compare.iter_mut().zip(mask) {
            *c &= m;
        }
        let plain = cidr.is_multiple_of(8) && mask == ip_to_mask(compare);
        (mask, (!plain).then_some(cidr))
    } else {
        (ip_to_mask(compare), None)
    };
    Ok(IpFilter {
        mask,
        compare,
        ban_end: 0.0,
        ban_time: 0.0,
        cidr,
    })
}

/// the high `cidr` bits, as octets.
fn cidr_to_mask(cidr: u32) -> [u8; 4] {
    if cidr == 0 {
        return [0; 4];
    }
    (0xffff_ffffu32 << (32 - cidr)).to_be_bytes()
}

/// the octets up to the last non-zero one are kept.
fn ip_to_mask(compare: [u8; 4]) -> [u8; 4] {
    let kept = compare.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    let mut mask = [0u8; 4];
    for (i, m) in mask.iter_mut().enumerate() {
        if i < kept {
            *m = 0xff;
        }
    }
    mask
}

/// The end of the usage texts of removeip.
const REMOVE_ALL: &str =
    "Use removeAll to delete all ip filters which ipaddress or ipaddress/CIDR includes\n";

/// How long a ban lasts, as the texts of addip say it.
fn duration(ban_time: f32) -> String {
    if ban_time == 0.0 {
        "permanently".into()
    } else {
        format!("for {} minutes", fmt_g(f64::from(ban_time)))
    }
}

/// When a ban of `ban_time` minutes ends. The original adds the double `realtime` to the minutes.
pub(crate) fn ban_end(ban_time: f32, realtime: f64) -> f32 {
    if ban_time == 0.0 {
        0.0
    } else {
        (f64::from(ban_time) * 60.0 + realtime) as f32
    }
}

/// Prints the line of a ban, which the log gets too with `sv_logbans` on.
pub(crate) fn print_ban(cvars: &mut Cvars, out: &mut String, line: &str) {
    out.push_str(line);
    if cvars.float(CvarRef::Name("sv_logbans")) != 0.0 {
        cvars.log_printf(&line.raw(), Some(out));
    }
}

fn notify_ban_added(env: &mut Env, filter: &IpFilter) {
    let reason = duration(filter.ban_time);
    let line = format!("Ban: \"{filter}\" was added to the IP ban list {reason}\n");
    print_ban(env.cvars, env.out, &line);
}

/// A new ban also drops the players in the game that it covers. One who is still connecting stays,
/// as in the original.
pub fn addip(env: &mut Env, args: &Args) {
    if args.argc() != 3 {
        env.out.push_str(
            "Usage: addip <minutes> <ipaddress>\n       addip <minutes> <ipaddress/CIDR>\n\
             Use 0 minutes for permanent\nipaddress A.B.C.D/24 is equivalent to A.B.C.0 and A.B.C\n",
        );
        return;
    }
    if args.argv(1).iter().filter(|&&c| c == b'.').count() > 1 {
        env.out.push_str(
            "Invalid ban time! May be you mixed up ip address and ban time?\n\
             Usage: addip <minutes> <ipaddress>\nUse 0 minutes for permanent\n",
        );
        return;
    }
    let Some(sv) = env.sv.as_deref_mut() else {
        return;
    };
    let mut filter = match string_to_filter(&lossy(args.argv(2))) {
        Ok(f) => f,
        Err(msg) => {
            env.out.push_str(&msg);
            env.out.push_str(
                "Invalid IP address!\nUsage: addip <minutes> <ipaddress>\nUse 0 minutes for permanent\n",
            );
            return;
        }
    };
    let clock = sv.clock;
    filter.ban_time = atof(args.argv(1));
    let mut list = lock(&sv.filters);
    if let Some(number) = list.find(&filter) {
        // An old entry keeps its place and takes any time, a negative one too.
        filter.ban_end = ban_end(filter.ban_time, clock);
        list.put(number, filter);
    } else {
        if list.len() >= MAX_IPFILTERS {
            env.out.push_str("IP filter list is full\n");
            return;
        }
        // The original 0.0099999998f is the same f32 as 0.01.
        if filter.ban_time < 0.01 {
            filter.ban_time = 0.0;
        }
        filter.ban_end = ban_end(filter.ban_time, clock);
        let number = list.next_number;
        list.next_number += 1;
        list.put(number, filter);
        list.filterban = env.cvars.float(CvarRef::Name("sv_filterban"));
        let reason = duration(filter.ban_time);
        for p in sv.players.iter().filter(|p| p.active && !p.fake) {
            let Ok(address) = p.address.parse::<SocketAddrV4>() else {
                continue;
            };
            if list.filter_packet(address.ip().octets(), clock) {
                sv.kicks.push(KickRequest {
                    slot: p.slot,
                    print: Some(format!(
                        "The server operator has added you to banned list {reason}\n"
                    )),
                    reason: format!("Added to banned list {reason}"),
                });
            }
        }
    }
    // The net thread checks every packet against the list, and a log line may wait for the disk.
    drop(list);
    notify_ban_added(env, &filter);
}

pub fn removeip(env: &mut Env, args: &Args) {
    if !matches!(args.argc(), 2 | 3) {
        env.out.push_str(
            "Usage: removeip <ipaddress> {removeAll}\nremoveip <ipaddress/CIDR> {removeAll}\n",
        );
        env.out.push_str(REMOVE_ALL);
        return;
    }
    let Some(sv) = env.sv.as_deref() else {
        return;
    };
    let filter = match string_to_filter(&lossy(args.argv(1))) {
        Ok(f) => f,
        Err(msg) => {
            env.out.push_str(&msg);
            env.out.push_str(
                "Invalid IP address\nUsage: removeip <ipaddress> {removeAll}\n       \
                 removeip <ipaddress/CIDR> {removeAll}\n",
            );
            env.out.push_str(REMOVE_ALL);
            return;
        }
    };
    let mut list = lock(&sv.filters);
    // Any third word removes every entry that lies in the address.
    let found: Vec<u64> = if args.argc() == 2 {
        list.find(&filter).into_iter().collect()
    } else {
        let inside = list.entries.iter().filter(|(_, f)| filter.includes(f));
        inside.map(|(&number, _)| number).collect()
    };
    if found.is_empty() {
        let address = lossy(args.argv(1));
        env.out
            .push_str(&format!("removeip: couldn't find {address}.\n"));
        return;
    }
    for number in found {
        list.remove(number);
    }
    env.out.push_str("IP filter removed.\n");
}

/// With one word the entries show with their CIDR, and an address picks those that lie in it.
pub fn listip(env: &mut Env, args: &Args) {
    let Some(sv) = env.sv.as_deref() else {
        return;
    };
    let out = &mut *env.out;
    let list = lock(&sv.filters);
    if list.is_empty() {
        out.push_str("IP filter list: empty\n");
        return;
    }
    let mut wanted = None;
    if args.argc() == 2 && args.argv(1).first().is_some_and(u8::is_ascii_digit) {
        let address = lossy(args.argv(1));
        match string_to_filter(&address) {
            Ok(filter) => wanted = Some(filter),
            Err(msg) => {
                out.push_str(&msg);
                return;
            }
        }
        out.push_str(&format!("IP filter list for {address}:\n"));
    } else {
        out.push_str("IP filter list:\n");
    }
    for f in list.iter() {
        let [a, b, c, d] = f.compare;
        let line = if args.argc() == 2 {
            if wanted.is_some_and(|w| !w.includes(f)) {
                continue;
            }
            match f.ban_time {
                0.0 => format!("{f:<18} : permanent\n"),
                time => format!("{f:<18} : {} min\n", fmt_g(f64::from(time))),
            }
        } else if f.cidr.is_some() {
            continue;
        } else {
            let time = minutes_left(f.ban_time);
            format!("{a:3}.{b:3}.{c:3}.{d:3} : {time}\n")
        };
        out.push_str(&line);
    }
}

/// The time of a ban as listid and the old form of listip show it.
pub(crate) fn minutes_left(ban_time: f32) -> String {
    if ban_time == 0.0 {
        "permanent".into()
    } else {
        format!("{} min", fixed(ban_time, 3))
    }
}

/// `%.3f` and the like of printf, which spells a NaN in its own way.
pub(crate) fn fixed(value: f32, digits: usize) -> String {
    if value.is_nan() {
        fmt_g(f64::from(value))
    } else {
        format!("{value:.digits$}")
    }
}

/// Writes the permanent entries to the file of `listipcfgfile`.
pub fn writeip(env: &mut Env, _args: &Args) {
    let Some(sv) = env.sv.as_deref() else {
        return;
    };
    let mut text = String::new();
    for f in lock(&sv.filters).iter().filter(|f| f.ban_time == 0.0) {
        text.push_str(&format!("addip 0 {f}\n"));
    }
    let name = env.cvars.string(CvarRef::Name("listipcfgfile"));
    write_list(env.files, env.out, &cut_bytes(name, MAX_NAME), &text);
}

/// What fits in the `char name[MAX_PATH]` of a list's file.
pub(crate) const MAX_NAME: usize = 259;

/// Writes a ban list to `name`. The original opens any path; here the file is in the game folder.
pub(crate) fn write_list(files: Option<&GameFs>, out: &mut String, name: &str, text: &str) {
    out.push_str(&format!("Writing {name}.\n"));
    if files.is_none_or(|files| files.write_game(name, &text.raw()).is_err()) {
        out.push_str(&format!("Couldn't open {name}\n"));
    }
}

fn lossy(bytes: &[u8]) -> String {
    gs_proto::text::decode(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> IpFilter {
        string_to_filter(s).unwrap()
    }

    #[test]
    fn a_full_address_masks_every_octet_and_a_short_one_masks_the_octets_given() {
        assert_eq!(parse("1.2.3.4").mask, [255; 4]);
        assert_eq!(parse("10.0.0.0").mask, [255, 0, 0, 0]);
        assert_eq!(parse("10.0.0.0").compare, [10, 0, 0, 0]);
    }

    #[test]
    fn a_cidr_clears_the_bits_below_it() {
        let f = parse("10.1.2.3/8");
        assert_eq!(f.mask, [255, 0, 0, 0]);
        assert_eq!(f.compare, [10, 0, 0, 0]);
        assert!(f.matches([10, 9, 9, 9]));
        assert!(!f.matches([11, 0, 0, 0]));
    }

    #[test]
    fn bad_addresses_give_the_original_messages() {
        assert_eq!(
            string_to_filter("").unwrap_err(),
            "Bad filter address: empty string\n"
        );
        assert_eq!(
            string_to_filter("1.2.3.256").unwrap_err(),
            "Bad filter address: invalid octet, got 256\n"
        );
        // A short address is a prefix: "1.2.3" bans 1.2.3.x, as addip accepts it.
        assert_eq!(string_to_filter("1.2.3").unwrap().mask, [255, 255, 255, 0]);
        assert_eq!(
            string_to_filter("1.2.3.4.5").unwrap_err(),
            "Bad filter address: expected slash delimiter, but got '.'\n"
        );
    }

    #[test]
    fn the_check_drops_expired_entries_and_honours_the_mode() {
        let mut list = IpFilters::default();
        let ended = IpFilter {
            ban_end: 5.0,
            ..parse("10.0.0.1")
        };
        list.put(1, ended);
        list.put(2, parse("10.0.0.2"));
        assert!(list.filter_packet([10, 0, 0, 2], 100.0));
        assert!(!list.filter_packet([10, 0, 0, 3], 100.0));
        // The 10.0.0.1 ban ended at clock 5.
        assert!(list.filter_packet([10, 0, 0, 2], 100.0));
        assert_eq!(list.len(), 1);
    }

    /// SV_FilterPacket as it is written.
    fn walk(list: &mut Vec<IpFilter>, filterban: f32, ip: [u8; 4], realtime: f64) -> bool {
        let negative = filterban == 1.0;
        for i in (0..list.len()).rev() {
            let f = &list[i];
            let live = f.compare == [255; 4] || f.ban_end == 0.0 || f64::from(f.ban_end) > realtime;
            if !live {
                list.remove(i);
            } else if f.matches(ip) {
                return negative;
            }
        }
        !negative
    }

    /// The lookup answers as the walk over the list does, and leaves the same list behind.
    #[test]
    fn the_lookup_does_what_the_walk_over_the_list_does() {
        let mut seed = 1u32;
        let mut next = |below: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % below
        };
        let (mut hits, mut ended) = (0, 0);
        for round in 0..300 {
            let (mut list, mut model) = (IpFilters::default(), Vec::new());
            list.filterban = [1.0, 1.0, 0.0, 2.0][round % 4];
            let mut realtime = 1.0;
            for number in 1..120 {
                let part = |n: u32| if n == 4 { 255 } else { n };
                let ip = [(); 4].map(|()| part(next(5)) as u8);
                let [a, b, c, d] = ip;
                if next(3) == 0 {
                    let cidr = [0, 1, 7, 8, 15, 16, 24, 25, 31, 32][next(10) as usize];
                    let mut filter = parse(&format!("{a}.{b}.{c}.{d}/{cidr}"));
                    let times = [0.0, 0.0, f32::NAN, f32::INFINITY, -3.0];
                    let end = realtime as f32 + next(40) as f32;
                    filter.ban_end = times.get(next(9) as usize).copied().unwrap_or(end);
                    let old = list.find(&filter);
                    list.put(old.unwrap_or(number), filter);
                    let same =
                        |f: &&mut IpFilter| (f.mask, f.compare) == (filter.mask, filter.compare);
                    match model.iter_mut().find(same) {
                        Some(f) => *f = filter,
                        None => model.push(filter),
                    }
                }
                realtime += f64::from(next(3));
                let before = model.len();
                let want = walk(&mut model, list.filterban, ip, realtime);
                assert_eq!(list.filter_packet(ip, realtime), want, "{ip:?}");
                let texts = |f: &IpFilter| (f.to_string(), f.ban_end.to_bits());
                let got: Vec<_> = list.iter().map(texts).collect();
                assert_eq!(got, model.iter().map(texts).collect::<Vec<_>>());
                hits += usize::from(want);
                ended += before - model.len();
            }
        }
        assert!(hits > 1000 && ended > 1000, "{hits} hits, {ended} ended");
    }

    #[test]
    fn the_ban_reply_is_a_print_packet_with_one_nul() {
        let r = ban_reply();
        assert_eq!(&r[..5], &[0xff, 0xff, 0xff, 0xff, 108]);
        assert_eq!(r.last(), Some(&0));
        assert_eq!(
            &r[5..r.len() - 1],
            b"You have been banned from this server.\n"
        );
    }
}
