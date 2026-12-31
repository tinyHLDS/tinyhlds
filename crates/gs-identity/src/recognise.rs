//! The formats of the tickets, all little-endian. Every byte of a ticket is the client's.

use std::net::Ipv4Addr;

use crate::{rijndael, ruled, salted, Config, Id, Kind, Rule};
use sha2::{Digest, Sha256};

/// What a connect packet brought that Steam did not confirm.
#[derive(Clone, Copy)]
pub struct Given<'a> {
    pub ticket: &'a [u8],
    pub protocol: i32,
    /// The userinfo keys `*HID` and `*hltv`.
    pub hid: &'a [u8],
    pub hltv: &'a [u8],
    pub ip: Ipv4Addr,
}

/// The number of a serial that some disks report although it is not theirs.
const BAD_SERIAL: &[u8] = b"0000_0000_0000_0000_0000_0100_0";

const KEY: &[u8; 32] = b"_YOU_SERIOUSLY_NEED_TO_GET_LAID_";
/// `rev`.
const SIGNATURE: u32 = 0x0072_6576;
/// The same number scrambles the ids of two formats.
const SCRAMBLE: u32 = 0xC971_0266;

/// What the prefix of an id says about where its number came from.
const VOLUME: u8 = 1;
const SERIAL: u8 = 2;
const FILE: u8 = 3;
const SXE: u8 = 4;

/// What a ticket says: a kind, and for a kind with a number the bytes that the id is made of.
struct Found {
    kind: Kind,
    /// The client's number before the salt. 0 and 1 are no number.
    number: u32,
    prefix: u8,
    data: Vec<u8>,
}

impl Found {
    fn none(kind: Kind) -> Self {
        Self {
            kind,
            number: 1,
            prefix: 0,
            data: Vec::new(),
        }
    }

    fn word(kind: Kind, number: u32, prefix: u8, data: u32) -> Self {
        Self {
            kind,
            number,
            prefix,
            data: data.to_le_bytes().to_vec(),
        }
    }
}

fn word(ticket: &[u8], at: usize) -> Option<u32> {
    let bytes = ticket.get(at..at + 4)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

/// The hash of a C string, whose bytes are signed.
fn text_hash(text: &[u8]) -> u32 {
    until_nul(text).iter().fold(0x4E67_C6A7u32, |hash, &c| {
        let c = c as i8 as u32;
        hash ^ (hash >> 2)
            .wrapping_add(c)
            .wrapping_add(hash.wrapping_mul(32))
    })
}

fn until_nul(text: &[u8]) -> &[u8] {
    text.split(|&c| c == 0).next().unwrap_or_default()
}

/// A disk's serial number, or the number of its first volume.
fn serial(kind: Kind, serial: &[u8]) -> Found {
    let serial = until_nul(serial);
    let number = serial.iter().try_fold(0u32, |sum, &c| {
        let digit = c.is_ascii_digit().then(|| u32::from(c - b'0'))?;
        sum.checked_mul(10)?.checked_add(digit)
    });
    let (prefix, data) = match number {
        Some(number) if number != u32::MAX => {
            let volume = number & 0x7FFF_FFFF;
            let data = if volume == 0 {
                Vec::new()
            } else {
                volume.to_le_bytes().to_vec()
            };
            (VOLUME, data)
        }
        _ => {
            let kept = serial.iter().filter(|c| !b" \\/-".contains(c));
            (SERIAL, kept.copied().collect())
        }
    };
    if data.is_empty() {
        return Found::none(kind);
    }
    Found {
        kind,
        number: text_hash(&data) << 1,
        prefix,
        data,
    }
}

/// The head of the RevEmu formats: a version, the hash of the serial, two signatures, and
/// the account number, which is twice the hash.
fn rev_head(ticket: &[u8], version: u32) -> Option<u32> {
    let hash = word(ticket, 4)?;
    (word(ticket, 0)? == version
        && word(ticket, 8)? == SIGNATURE
        && word(ticket, 12)? == 0
        && word(ticket, 16)? == hash << 1)
        .then_some(hash)
}

/// The two newer formats: the serial, encrypted with a key that is encrypted itself, and the
/// SHA-256 of the serial. `at` is where the three blocks of 32 bytes start.
fn encrypted(kind: Kind, ticket: &[u8], at: usize) -> Option<Found> {
    let hash = rev_head(ticket, 0x53)?;
    let blocks = ticket.get(at..at + 96)?;
    let key = rijndael::decrypt(KEY, blocks[32..64].try_into().ok()?);
    let data = rijndael::decrypt(&key, blocks[..32].try_into().ok()?);
    if Sha256::digest(data)[..] != blocks[64..] || text_hash(&data) != hash {
        return None;
    }
    Some(serial(kind, &data))
}

/// The older RevEmu format: the serial as it is, in 128 bytes.
fn plain(ticket: &[u8]) -> Option<Found> {
    let text = ticket.get(24..152)?;
    let hash = rev_head(ticket, 0x4A)?;
    let text = &text[..127];
    (text_hash(text) == hash).then(|| serial(Kind::RevEmu, text))
}

/// `%X`: blanks, a sign, `0x`, then digits, and too large a number is the largest.
fn hex(text: &[u8]) -> Option<u32> {
    let mut text = text.trim_ascii_start();
    let negative = text.first() == Some(&b'-');
    if negative || text.first() == Some(&b'+') {
        text = &text[1..];
    }
    if let [b'0', b'x' | b'X', digit, ..] = text {
        if digit.is_ascii_hexdigit() {
            text = &text[2..];
        }
    }
    let mut digits = text.iter().map_while(|&c| char::from(c).to_digit(16));
    let first = digits.next()?;
    let number = digits.try_fold(first, |sum, digit| sum.checked_mul(16)?.checked_add(digit));
    Some(match number {
        Some(number) if negative => number.wrapping_neg(),
        Some(number) => number,
        None => u32::MAX,
    })
}

fn find(config: &Config, given: &Given) -> Option<Found> {
    let ticket = given.ticket;
    let len = ticket.len();
    if !given.hltv.is_empty() {
        return Some(Found::none(Kind::Hltv));
    }
    if config.sxe_ids {
        if let Some(number) = hex(given.hid) {
            return Some(if number == 0 {
                Found::none(Kind::Sxe)
            } else {
                Found::word(Kind::Sxe, number << 1, SXE, number)
            });
        }
    }
    let marks = [(0, 0xD4CA_7F7B), (4, 0xC7DB_6023), (8, 0x6D6A_2E1F)];
    let mut marks = marks.into_iter().chain([(20, 0xB4C4_3105)]);
    if len == 0x300 && marks.any(|(at, mark)| word(ticket, at) == Some(mark)) {
        return Some(Found::none(Kind::Setti));
    }
    if len == 28 && word(ticket, 0) == Some(0x14) {
        let account = word(ticket, 12)?;
        return Some(match account {
            0 | 1234 => Found::none(Kind::Avsmp),
            _ => Found::word(Kind::Avsmp, account, FILE, account),
        });
    }
    if len >= 136 {
        if let Some(found) = encrypted(Kind::RevEmu2013, ticket, 40) {
            return Some(found);
        }
    }
    if len >= 120 {
        if let Some(found) = encrypted(Kind::SteamClient2009, ticket, 24) {
            return Some(found);
        }
    }
    if let Some(found) = plain(ticket) {
        return Some(found);
    }
    if len == 10 && ticket[..2] == [0xFF; 2] && ticket[8..] == [0; 2] {
        let volume = word(ticket, 4)? & 0x7FFF_FFFF;
        return Some(match volume {
            0 => Found::none(Kind::OldRevEmu),
            _ => Found::word(Kind::OldRevEmu, (volume ^ SCRAMBLE) << 1, VOLUME, volume),
        });
    }
    if len == 0x300 && word(ticket, 80) == Some(u32::MAX) {
        let account = word(ticket, 84)?;
        let number = account ^ SCRAMBLE;
        return Some(match account {
            8 | 777 => Found::none(Kind::SteamEmu),
            _ => Found::word(Kind::SteamEmu, number << 1, VOLUME, number & 0x7FFF_FFFF),
        });
    }
    match given.protocol {
        47 => Some(Found::none(Kind::NoSteam47)),
        48 => Some(Found::none(Kind::NoSteam48)),
        _ => None,
    }
}

/// The kind of a client that Steam did not confirm, and its id. No id means that it is not
/// let in. None for a protocol that no kind has.
pub fn recognise(config: &Config, given: &Given) -> Option<(Kind, Option<Id>)> {
    let found = find(config, given)?;
    let mut kind = found.kind;
    let mut own = None;
    let mut rule = None;
    if kind.has_number() {
        if found.number <= 1 {
            kind = Kind::SteamPending;
        } else {
            if BAD_SERIAL.starts_with(&found.data[..found.data.len().min(BAD_SERIAL.len())]) {
                rule = Some(Rule::ByAddressValve);
            }
            let used = config.data_len(found.data.len());
            own = config
                .salt
                .as_deref()
                .map(|salt| (found.prefix, salted(&found.data[..used], salt)));
        }
    }
    let rule = rule.unwrap_or_else(|| config.rule(kind));
    // HLTV from the one address that the owner names is let in although HLTV is refused.
    let rule = match rule {
        Rule::Refused if kind == Kind::Hltv && config.hltv_from == Some(given.ip) => Rule::Hltv,
        rule => rule,
    };
    Some((kind, ruled(rule, given.ip, own)))
}
