//! Who a player is: which kind of client sent a connect packet, and which id it gets.
//! The settings are `addons/th/configs/identity.toml`.
//!
//! Nothing here confirms an id. Only Steam does, in the engine, and every id made here from
//! what a client sent carries a number that Steam's own ids never do (see `Id::Account`).

use std::net::Ipv4Addr;

use sha2::{Digest, Sha256};

mod config;
mod queries;
mod recognise;
mod rijndael;
#[cfg(test)]
mod tests;

pub use config::{add_salt, parse, Config, Rule};
pub use queries::{Answer, Guard, Queries};
pub use recognise::{recognise, Given};

/// The kinds of client, in the order they are tried. `Steam` is asked before all of them,
/// and `SteamPending` is a kind with a number that came out as none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Hltv,
    Sxe,
    Setti,
    Avsmp,
    RevEmu2013,
    SteamClient2009,
    RevEmu,
    OldRevEmu,
    SteamEmu,
    NoSteam47,
    NoSteam48,
    Steam,
    SteamPending,
}

impl Kind {
    pub const ALL: [Kind; 13] = [
        Kind::Hltv,
        Kind::Sxe,
        Kind::Setti,
        Kind::Avsmp,
        Kind::RevEmu2013,
        Kind::SteamClient2009,
        Kind::RevEmu,
        Kind::OldRevEmu,
        Kind::SteamEmu,
        Kind::NoSteam47,
        Kind::NoSteam48,
        Kind::Steam,
        Kind::SteamPending,
    ];

    /// The name in the settings and for scripts.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Hltv => "hltv",
            Kind::Sxe => "sxe",
            Kind::Setti => "setti",
            Kind::Avsmp => "avsmp",
            Kind::RevEmu2013 => "revemu-2013",
            Kind::SteamClient2009 => "steamclient-2009",
            Kind::RevEmu => "revemu",
            Kind::OldRevEmu => "old-revemu",
            Kind::SteamEmu => "steam-emu",
            Kind::NoSteam47 => "no-steam-47",
            Kind::NoSteam48 => "no-steam-48",
            Kind::Steam => "steam",
            Kind::SteamPending => "steam-pending",
        }
    }

    /// Whether a client of this kind has a number of its own.
    pub fn has_number(self) -> bool {
        !matches!(
            self,
            Kind::Hltv | Kind::Setti | Kind::NoSteam47 | Kind::NoSteam48 | Kind::SteamPending
        )
    }
}

/// The id a client is shown, banned and listed by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Id {
    /// `STEAM_p:a:b` or `VALVE_p:a:b`. `prefix` 0 is Steam's own, 1 to 4 say what kind of
    /// data the client sent, 6 is an id made from the address.
    Account {
        valve: bool,
        prefix: u8,
        account: u32,
    },
    /// `STEAM_ID_LAN` or `VALVE_ID_LAN`.
    Lan { valve: bool },
    /// `STEAM_ID_PENDING` or `VALVE_ID_PENDING`.
    Pending { valve: bool },
    /// `STEAM_666:88:666`.
    Stars,
    /// `HLTV`.
    Hltv,
}

/// The prefix of an id made from the address.
const BY_ADDRESS: u8 = 6;

/// The id made from an address: MurmurHash3 (32 bits) of its four bytes.
pub fn address_account(ip: Ipv4Addr) -> u32 {
    let mut k = u32::from_le_bytes(ip.octets());
    k = k.wrapping_mul(0xcc9e_2d51).rotate_left(15);
    k = k.wrapping_mul(0x1b87_3593);
    let mut h = 0xA95C_E2B9 ^ k;
    h = h.rotate_left(13).wrapping_mul(5).wrapping_add(0xe654_6b64);
    h ^= 4;
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

/// The id that a rule gives, or None for `Refused`. `own` is the client's own number and its
/// prefix; without one the rules that need it refuse.
pub fn ruled(rule: Rule, ip: Ipv4Addr, own: Option<(u8, u32)>) -> Option<Id> {
    let account = |valve, own: (u8, u32)| Id::Account {
        valve,
        prefix: own.0,
        account: own.1,
    };
    let by_address = (BY_ADDRESS, address_account(ip));
    Some(match rule {
        Rule::Own => account(false, own?),
        Rule::OwnValve => account(true, own?),
        Rule::ByAddress => account(false, by_address),
        Rule::ByAddressValve => account(true, by_address),
        Rule::Hltv => Id::Hltv,
        Rule::Lan => Id::Lan { valve: false },
        Rule::ValveLan => Id::Lan { valve: true },
        Rule::Pending => Id::Pending { valve: false },
        Rule::ValvePending => Id::Pending { valve: true },
        Rule::Stars => Id::Stars,
        Rule::Refused => return None,
    })
}

/// The number of a client's own id, from the data it sent and the server's salt. A client
/// cannot choose it, and without the salt nobody can compute it.
fn salted(data: &[u8], salt: &[u8]) -> u32 {
    let hash = Sha256::new()
        .chain_update(data)
        .chain_update(salt)
        .finalize();
    u32::from_le_bytes([hash[8], hash[9], hash[10], hash[11]]).rotate_left(1)
}
