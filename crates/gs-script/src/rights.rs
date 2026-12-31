//! Who may do what: `configs/admins.toml`, `configs/commands.toml`, and what plugins add.
//!
//! Nothing is kept per player but what a script granted, so a reload of the files applies
//! to the players who are connected. A password is kept only as its SHA-256.

use gs_proto::text::Text as _;
use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;

use gs_hooks::surface::EngineApi;
use sha2::{Digest, Sha256};

use crate::cfg::{self, Doc, Val};

/// The most entries of the files or of a source, the most that plugins add, and the most
/// players with a right that a script granted or took.
const MAX_ENTRIES: usize = 4096;
const MAX_ADDED: usize = 1024;
const MAX_GRANTS: usize = 128;
const MAX_WORDS: usize = 64;

/// The right that stands for every other, and the one it does not hold.
pub(crate) const ALL: &str = "all";
pub(crate) const IGNORE_IMMUNITY: &str = "ignore_immunity";

/// What makes a player the owner of an entry.
#[derive(Clone, Debug)]
pub(crate) enum By {
    SteamId(String),
    /// An address and the bits of its prefix.
    Ip(Ipv4Addr, u8),
    Name(String),
    Tag(String),
}

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) by: By,
    password: Option<[u8; 32]>,
    pub(crate) group: String,
    pub(crate) rights: BTreeSet<String>,
}

impl Entry {
    pub(crate) fn has_password(&self) -> bool {
        self.password.is_some()
    }
}

/// What the server knows of a client.
#[derive(Default)]
pub(crate) struct Subject {
    pub(crate) userid: i32,
    pub(crate) auth: String,
    pub(crate) ip: Option<Ipv4Addr>,
    pub(crate) name: String,
    password: String,
    /// `identity.toml` found this id, Steam did not confirm it, and the owner did not say
    /// that it counts all the same.
    unconfirmed: bool,
}

impl Subject {
    pub(crate) fn of(eng: &mut dyn EngineApi, ent: u16, password_key: &str) -> Subject {
        Subject {
            userid: eng.player_userid(ent),
            auth: eng.player_auth_id(ent),
            ip: eng.player_address(ent).map(|a| *a.ip()),
            name: eng.info_key_value(ent, "name"),
            password: eng.info_key_value(ent, password_key),
            unconfirmed: eng.client_identity(ent).is_some_and(|i| !i.admin_by_id),
        }
    }
}

/// Whether `auth` is an id of an account. `STEAM_ID_LAN`, `STEAM_ID_PENDING`, `BOT` and
/// `HLTV` are none: many clients can have them.
pub(crate) fn trusted_id(auth: &str) -> bool {
    let Some(rest) = auth
        .strip_prefix("STEAM_")
        .or_else(|| auth.strip_prefix("VALVE_"))
    else {
        return false;
    };
    let parts: Vec<&str> = rest.split(':').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn digest(text: &str) -> [u8; 32] {
    Sha256::digest(text.raw()).into()
}

/// Compares without a stop at the first difference.
fn same(a: &[u8; 32], b: &[u8; 32]) -> bool {
    std::hint::black_box(a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y))) == 0
}

/// A password of a file: plain text, or `sha256:` and 64 hex digits.
fn password(text: &str) -> Result<[u8; 32], String> {
    let Some(hex) = text.strip_prefix("sha256:") else {
        if text.is_empty() {
            return Err("an empty password".to_string());
        }
        return Ok(digest(text));
    };
    let mut out = [0; 32];
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("sha256: takes 64 hex digits".to_string());
    }
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Whether `word` can be the name of a right.
pub(crate) fn right_word(word: &str) -> bool {
    (1..=32).contains(&word.len())
        && word
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn words(value: &Val) -> Result<BTreeSet<String>, String> {
    let Val::List(list) = value else {
        return Err("a list of rights is expected".to_string());
    };
    if list.len() > MAX_WORDS {
        return Err("too many rights".to_string());
    }
    list.iter()
        .map(|v| match v {
            Val::Str(s) if right_word(s) => Ok(s.clone()),
            _ => Err("a right is a word of a-z, 0-9 and _".to_string()),
        })
        .collect()
}

fn address(text: &str) -> Result<(Ipv4Addr, u8), String> {
    let (ip, bits) = text.split_once('/').unwrap_or((text, "32"));
    match (ip.parse(), bits.parse::<u8>()) {
        (Ok(ip), Ok(bits)) if bits <= 32 => Ok((ip, bits)),
        _ => Err(format!("{text} is no address or range")),
    }
}

/// One `[[admin]]` table, or one table of a script.
pub(crate) fn entry(
    table: &Doc,
    groups: &BTreeMap<String, BTreeSet<String>>,
) -> Result<Entry, String> {
    let (mut by, mut secret, mut group, mut rights) = (None, None, String::new(), BTreeSet::new());
    for (key, item) in table {
        let text = || match &item.value {
            Val::Str(s) => Ok(s.clone()),
            _ => Err(format!("{key} is a text")),
        };
        let next = match key.as_str() {
            "steam_id" => Some(By::SteamId(text()?)),
            "ip" => {
                let (ip, bits) = address(&text()?)?;
                Some(By::Ip(ip, bits))
            }
            "player_name" => Some(By::Name(text()?.trim().to_string())),
            "tag" => Some(By::Tag(text()?)),
            "password" => {
                secret = Some(password(&text()?)?);
                None
            }
            "group" => {
                group = text()?;
                let of_group = groups
                    .get(&group)
                    .ok_or_else(|| format!("there is no group {group}"))?;
                rights.extend(of_group.iter().cloned());
                None
            }
            "can" => {
                rights.extend(words(&item.value)?);
                None
            }
            // `name` is for the reader of the file.
            "name" => None,
            _ => return Err(format!("there is no key {key}")),
        };
        if let Some(next) = next {
            if by.replace(next).is_some() {
                return Err("one of steam_id, ip, player_name and tag is allowed".to_string());
            }
        }
    }
    let by = by.ok_or("one of steam_id, ip, player_name and tag is needed")?;
    match &by {
        By::SteamId(id) if !trusted_id(id) => {
            return Err(format!("{id} is no id of an account"));
        }
        By::Name(n) | By::Tag(n) if n.is_empty() => return Err("an empty name".to_string()),
        By::Name(_) | By::Tag(_) if secret.is_none() => {
            return Err("a name or a tag needs a password".to_string());
        }
        _ => {}
    }
    Ok(Entry {
        by,
        password: secret,
        group,
        rights,
    })
}

/// The entries, the rights of all, and the entries that were refused.
pub(crate) type Parsed = (Vec<Entry>, BTreeSet<String>, Vec<String>);

/// The entries of `admins.toml`, and `everyone`. An error of the whole file gives nothing;
/// an entry with an error is left out and reported in the second list.
pub(crate) fn parse_admins(text: &str) -> Result<Parsed, String> {
    let doc = cfg::parse(text)?;
    let mut groups = BTreeMap::new();
    let mut everyone = BTreeSet::new();
    let mut entries = Vec::new();
    let mut bad = Vec::new();
    for (key, item) in cfg::in_order(&doc) {
        match (key.as_str(), &item.value) {
            ("everyone", value) => {
                everyone = words(value).map_err(|e| format!("line {}: {e}", item.line))?;
            }
            ("groups", Val::Table(t)) => {
                for (name, group) in t {
                    let can = match &group.value {
                        Val::Table(g) if g.len() == 1 => g.get("can").map(|c| words(&c.value)),
                        _ => None,
                    };
                    match can {
                        Some(Ok(can)) => {
                            groups.insert(name.clone(), can);
                        }
                        _ => bad.push(format!(
                            "line {}: group {name} takes can = [rights]",
                            group.line
                        )),
                    }
                }
            }
            ("admin", Val::List(_)) => {}
            _ => {
                return Err(format!(
                    "line {}: the file takes everyone, [groups.x] and [[admin]]",
                    item.line
                ))
            }
        }
    }
    // The groups first: an entry may stand above its group.
    if let Some(Val::List(list)) = doc.get("admin").map(|i| &i.value) {
        for (i, value) in list.iter().enumerate().take(MAX_ENTRIES) {
            let made = match value {
                Val::Table(t) => entry(t, &groups).map_err(|e| {
                    let line = t.values().map(|i| i.line).min().unwrap_or(0);
                    format!("line {line}: {e}")
                }),
                _ => Err(format!("admin {} is no table", i + 1)),
            };
            match made {
                Ok(e) => entries.push(e),
                Err(e) => bad.push(e),
            }
        }
    }
    Ok((entries, everyone, bad))
}

/// The rights of one player: what it has and what was taken from it.
#[derive(Default)]
pub(crate) struct Held {
    have: BTreeSet<String>,
    taken: BTreeSet<String>,
}

impl Held {
    pub(crate) fn has(&self, word: &str) -> bool {
        !self.taken.contains(word)
            && (self.have.contains(word) || word != IGNORE_IMMUNITY && self.have.contains(ALL))
    }

    pub(crate) fn words(&self) -> impl Iterator<Item = &String> {
        self.have.difference(&self.taken)
    }
}

/// The plugin that gave the entries, the entries, and whether the file counts too.
type Source = (&'static str, Vec<Entry>, bool);

/// What one plugin had put in.
pub(crate) struct Taken {
    added: Vec<(&'static str, Entry)>,
    source: Option<Source>,
}

#[derive(Default)]
pub(crate) struct Rights {
    file: Vec<Entry>,
    everyone: BTreeSet<String>,
    /// What a plugin gave in place of the file, as from a database.
    source: Option<Source>,
    added: Vec<(&'static str, Entry)>,
    /// By userid: the rights added and removed by scripts.
    grants: BTreeMap<i32, (BTreeSet<String>, BTreeSet<String>)>,
}

impl Rights {
    pub(crate) fn set_file(&mut self, entries: Vec<Entry>, everyone: BTreeSet<String>) {
        (self.file, self.everyone) = (entries, everyone);
    }

    /// The entries in force.
    pub(crate) fn entries(&self) -> impl Iterator<Item = &Entry> {
        let (file, source): (&[Entry], &[Entry]) = match &self.source {
            None => (&self.file, &[]),
            Some((_, list, with_file)) => (if *with_file { &self.file } else { &[] }, list),
        };
        let added = self.added.iter().map(|(_, e)| e);
        file.iter().chain(source).chain(added)
    }

    pub(crate) fn add(&mut self, plugin: &'static str, entry: Entry) -> Result<(), String> {
        if self.added.len() >= MAX_ADDED {
            return Err("too many admins are added".to_string());
        }
        self.added.push((plugin, entry));
        Ok(())
    }

    /// Takes the entries in place of the file, or with it; None brings the file back.
    pub(crate) fn set_source(
        &mut self,
        plugin: &'static str,
        entries: Option<Vec<Entry>>,
        with_file: bool,
    ) -> Result<(), String> {
        if entries.as_ref().is_some_and(|e| e.len() > MAX_ENTRIES) {
            return Err("too many admins".to_string());
        }
        self.source = entries.map(|e| (plugin, e, with_file));
        Ok(())
    }

    pub(crate) fn clear(&mut self, plugin: &str) {
        self.added.retain(|(p, _)| *p != plugin);
    }

    /// Takes out what `plugin` put in, when it unloads or loads again.
    pub(crate) fn take(&mut self, plugin: &str) -> Taken {
        let (added, others) = std::mem::take(&mut self.added)
            .into_iter()
            .partition(|(p, _)| *p == plugin);
        self.added = others;
        let own = self.source.as_ref().is_some_and(|(p, ..)| *p == plugin);
        Taken {
            added,
            source: if own { self.source.take() } else { None },
        }
    }

    /// Puts back what `take` took, in place of what a failed load added.
    pub(crate) fn restore(&mut self, plugin: &str, taken: Taken) {
        drop(self.take(plugin));
        self.added.extend(taken.added);
        self.source = self.source.take().or(taken.source);
    }

    /// Adds or takes a right of the client with `userid`, until it leaves.
    pub(crate) fn grant(
        &mut self,
        userid: i32,
        word: &str,
        give: bool,
        connected: impl Fn(i32) -> bool,
    ) -> Result<(), String> {
        if !right_word(word) {
            return Err("a right is a word of a-z, 0-9 and _".to_string());
        }
        if !self.grants.contains_key(&userid) && self.grants.len() >= MAX_GRANTS {
            self.grants.retain(|&u, _| connected(u));
            if self.grants.len() >= MAX_GRANTS {
                return Err("too many players have granted rights".to_string());
            }
        }
        let (added, removed) = self.grants.entry(userid).or_default();
        let (to, from) = if give {
            (added, removed)
        } else {
            (removed, added)
        };
        from.remove(word);
        if to.len() >= MAX_WORDS {
            return Err("too many rights".to_string());
        }
        to.insert(word.to_string());
        Ok(())
    }

    pub(crate) fn held(&self, who: &Subject) -> Held {
        let mut held = Held {
            have: self.everyone.clone(),
            taken: BTreeSet::new(),
        };
        let given = digest(&who.password);
        for e in self.entries() {
            let owner = match &e.by {
                By::SteamId(id) => !who.unconfirmed && trusted_id(&who.auth) && *id == who.auth,
                By::Ip(ip, bits) => who.ip.is_some_and(|a| {
                    let mask = u32::MAX.checked_shl(32 - u32::from(*bits)).unwrap_or(0);
                    u32::from(a) & mask == u32::from(*ip) & mask
                }),
                By::Name(name) => who.name.trim().eq_ignore_ascii_case(name),
                By::Tag(tag) => has_tag(&who.name, tag),
            };
            if owner && e.password.is_none_or(|p| same(&p, &given)) {
                held.have.extend(e.rights.iter().cloned());
            }
        }
        if let Some((added, removed)) = self.grants.get(&who.userid) {
            held.have.extend(added.iter().cloned());
            held.taken.extend(removed.iter().cloned());
        }
        held
    }

    /// Whether a client may not use `name`: it is protected and none of its entries takes
    /// the password.
    pub(crate) fn refuses(&self, name: &str, password: &str) -> bool {
        let given = digest(password);
        let mut protected = false;
        for e in self.entries() {
            let applies = match &e.by {
                By::Name(n) => name.trim().eq_ignore_ascii_case(n),
                By::Tag(tag) => has_tag(name, tag),
                _ => false,
            };
            if applies {
                if e.password.is_some_and(|p| same(&p, &given)) {
                    return false;
                }
                protected = true;
            }
        }
        protected
    }
}

fn has_tag(name: &str, tag: &str) -> bool {
    name.to_ascii_lowercase()
        .contains(&tag.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(auth: &str) -> Subject {
        Subject {
            userid: 1,
            auth: auth.to_string(),
            ip: None,
            name: "x".to_string(),
            password: String::new(),
            unconfirmed: false,
        }
    }

    #[test]
    fn d1_only_a_validated_steam_id_has_the_rights_of_its_entry() {
        let text = "[[admin]]\nsteam_id = \"STEAM_0:1:12345\"\ncan = [\"kick\"]\n";
        let (entries, everyone, bad) = parse_admins(text).expect("toml");
        assert!(bad.is_empty(), "{bad:?}");
        let mut rights = Rights::default();
        rights.set_file(entries, everyone);
        assert!(rights.held(&who("STEAM_0:1:12345")).has("kick"));
        assert!(!rights.held(&who("STEAM_0:1:1234")).has("kick"));
        for id in [
            "STEAM_ID_LAN",
            "STEAM_ID_PENDING",
            "VALVE_ID_LAN",
            "BOT",
            "HLTV",
        ] {
            assert!(!trusted_id(id), "{id}");
            let text = format!("[[admin]]\nsteam_id = \"{id}\"\ncan = [\"kick\"]\n");
            let (entries, _, bad) = parse_admins(&text).expect("toml");
            assert!(entries.is_empty() && bad.len() == 1, "{id}: {bad:?}");
        }
    }
}
