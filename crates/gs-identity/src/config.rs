//! `identity.toml`.

use std::net::Ipv4Addr;

use toml::{Table, Value};

use crate::queries::{self, Queries};
use crate::Kind;

/// What id a kind of client gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    Own,
    OwnValve,
    ByAddress,
    ByAddressValve,
    Hltv,
    Lan,
    Pending,
    ValveLan,
    ValvePending,
    Stars,
    Refused,
}

impl Rule {
    const WORDS: [(&'static str, Rule); 11] = [
        ("own", Rule::Own),
        ("own-valve", Rule::OwnValve),
        ("by-address", Rule::ByAddress),
        ("by-address-valve", Rule::ByAddressValve),
        ("hltv", Rule::Hltv),
        ("lan", Rule::Lan),
        ("pending", Rule::Pending),
        ("valve-lan", Rule::ValveLan),
        ("valve-pending", Rule::ValvePending),
        ("666", Rule::Stars),
        ("refused", Rule::Refused),
    ];

    /// Whether two clients can tell each other apart by the id it gives.
    pub fn unique(self) -> bool {
        matches!(
            self,
            Rule::Own | Rule::OwnValve | Rule::ByAddress | Rule::ByAddressValve
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// None when it is too short: then no id is made from what a client sends.
    pub(crate) salt: Option<Vec<u8>>,
    /// Indexed by `Kind`.
    rules: [Rule; 13],
    /// Ids of the previous scheme used no more than 31 bytes of a serial.
    previous_scheme: bool,
    pub(crate) sxe_ids: bool,
    pub(crate) hltv_from: Option<Ipv4Addr>,
    /// 0 is no limit.
    pub clients_per_id: usize,
    pub admin_by_unconfirmed_id: bool,
    pub queries: Queries,
}

impl Default for Config {
    fn default() -> Self {
        let mut rules = [Rule::Own; 13];
        for kind in [
            Kind::Hltv,
            Kind::NoSteam47,
            Kind::NoSteam48,
            Kind::SteamPending,
        ] {
            rules[kind as usize] = Rule::Refused;
        }
        rules[Kind::Setti as usize] = Rule::ByAddress;
        Self {
            salt: None,
            rules,
            previous_scheme: false,
            sxe_ids: false,
            hltv_from: Some(Ipv4Addr::LOCALHOST),
            clients_per_id: 1,
            admin_by_unconfirmed_id: false,
            queries: Queries::default(),
        }
    }
}

/// The least bytes of a salt, and the most that count.
const SALT: (usize, usize) = (16, 63);

impl Config {
    pub fn rule(&self, kind: Kind) -> Rule {
        self.rules[kind as usize]
    }

    pub(crate) fn data_len(&self, len: usize) -> usize {
        if self.previous_scheme {
            len.min(31)
        } else {
            len
        }
    }
}

/// The settings in the text of `identity.toml`, or None when it does not say `enabled`.
/// Each wrong value adds a line to `lines` and keeps its default.
pub fn parse(text: &str, lines: &mut Vec<String>) -> Option<Config> {
    let table = match text.parse::<Table>() {
        Ok(table) => table,
        Err(error) => {
            let error = error.message().replace('\n', " ");
            lines.push(format!("identity.toml: {error}; identity is off"));
            return None;
        }
    };
    let mut config = Config::default();
    let mut enabled = false;
    let mut salt = String::new();
    let mut wrong = |key: &str, wanted: &str| {
        lines.push(format!("identity.toml: {key} must be {wanted}"));
    };
    for (key, value) in &table {
        let flag = |wrong: &mut dyn FnMut(&str, &str), old| {
            value.as_bool().unwrap_or_else(|| {
                wrong(key, "true or false");
                old
            })
        };
        match key.as_str() {
            "enabled" => enabled = flag(&mut wrong, enabled),
            "sxe_ids" => config.sxe_ids = flag(&mut wrong, config.sxe_ids),
            "admin_by_unconfirmed_id" => {
                config.admin_by_unconfirmed_id = flag(&mut wrong, config.admin_by_unconfirmed_id);
            }
            "salt" => match value.as_str() {
                Some(text) => salt = text.to_owned(),
                None => wrong(key, "a text in quotes"),
            },
            "id_scheme" => match value.as_str() {
                Some("current") => config.previous_scheme = false,
                Some("previous") => config.previous_scheme = true,
                _ => wrong(key, "\"current\" or \"previous\""),
            },
            "hltv_from" => match value.as_str().map(|text| (text, text.parse())) {
                Some(("", _)) => config.hltv_from = None,
                Some((_, Ok(ip))) => config.hltv_from = Some(ip),
                _ => wrong(key, "an IPv4 address or \"\""),
            },
            "clients_per_id" => match value.as_integer() {
                Some(n @ 0..=32) => config.clients_per_id = n as usize,
                _ => wrong(key, "a number from 0 to 32"),
            },
            "ids" => match value {
                Value::Table(ids) => read_ids(&mut config, ids, &mut wrong),
                _ => wrong(key, "a table"),
            },
            "queries" => match value {
                Value::Table(table) => queries::read(&mut config.queries, table, &mut wrong),
                _ => wrong(key, "a table"),
            },
            _ => wrong(key, "removed: there is no such setting"),
        }
    }
    if !enabled {
        return None;
    }
    // lossy: the salt from a UTF-8 file of the program
    let bytes = salt.as_bytes();
    if bytes.len() >= SALT.0 {
        config.salt = Some(bytes[..bytes.len().min(SALT.1)].to_vec());
    } else {
        lines.push(format!(
            "identity.toml: salt needs {} characters or more; without it no id is made from \
             what a client sends, and such clients are refused where their rule is \"own\"",
            SALT.0
        ));
    }
    Some(config)
}

fn read_ids(config: &mut Config, ids: &Table, wrong: &mut dyn FnMut(&str, &str)) {
    for (name, value) in ids {
        let key = format!("ids.{name}");
        let Some(kind) = Kind::ALL.into_iter().find(|kind| kind.name() == name) else {
            wrong(&key, "removed: there is no such kind");
            continue;
        };
        let rule = Rule::WORDS
            .into_iter()
            .find(|(word, _)| value.as_str() == Some(word))
            .map(|(_, rule)| rule);
        match rule {
            Some(Rule::Own | Rule::OwnValve) if !kind.has_number() => {
                wrong(&key, "another word: this kind has no id of its own");
            }
            Some(Rule::Hltv) if kind != Kind::Hltv => wrong(&key, "another word: only for hltv"),
            Some(rule) => config.rules[kind as usize] = rule,
            None => {
                let words: Vec<&str> = Rule::WORDS.iter().map(|(word, _)| *word).collect();
                wrong(&key, &format!("one of {}", words.join(", ")));
            }
        }
    }
}
