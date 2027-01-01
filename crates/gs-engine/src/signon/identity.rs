//! `identity.toml`: what kind of client connects and which id it gets (the crate
//! `gs-identity`). Without the file, or with `enabled = false`, nothing here changes anything.
//!
//! An id counts as confirmed only when it is the one that Steam approved.

use std::hash::{BuildHasher, RandomState};
use std::io::{self, Seek, Write};
use std::net::SocketAddrV4;
use std::path::Path;
use std::sync::Arc;

use gs_identity::{recognise, ruled, Config, Given, Id, Kind, Queries, Rule};

use super::*;
use crate::userban::{IdForm, UserId};

pub(crate) const CONFIG: &str = "addons/th/configs/identity.toml";
/// The older protocol that is let in beside the server's own.
pub(super) const OLD_PROTOCOL: i32 = 47;
pub(super) const IN_USE: &str = "Another player on this server has your id.\n";
const NOT_ALLOWED: &str = "This server does not let your kind of client in.\n";

/// What is known about the client of a slot.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Who {
    pub(crate) kind: Kind,
    pub(crate) protocol: u8,
    /// Steam approved the id that the client has.
    pub(crate) confirmed: bool,
    /// The owner lets admin rights count for this id without Steam's word for it.
    pub(crate) unconfirmed_admin: bool,
}

impl Who {
    /// Whether the client speaks the older protocol.
    pub(super) fn old(&self) -> bool {
        i32::from(self.protocol) == OLD_PROTOCOL
    }
}

pub(super) struct Known {
    pub(super) id: UserId,
    pub(super) who: Who,
    /// Whether the rule's id tells this client apart from others.
    unique: bool,
}

#[derive(Default)]
pub(super) struct Identity {
    config: Option<Config>,
    /// `config.queries`, shared with the net thread.
    queries: Option<Arc<Queries>>,
}

impl Identity {
    pub(super) fn on(&self) -> bool {
        self.config.is_some()
    }

    pub(super) fn queries(&self) -> Option<Arc<Queries>> {
        self.queries.clone()
    }

    /// Reads the settings. A file that cannot be read says so and leaves identity off. One
    /// without a salt gets a random one.
    pub(super) fn load(&mut self, files: &GameFs, cvars: &mut Cvars) {
        let mut lines = Vec::new();
        self.config = match files.game_path(CONFIG) {
            Some(path) => match std::fs::read_to_string(&path) {
                Ok(text) => {
                    let salted = gs_identity::add_salt(&text, &random_salt());
                    // A salt that is not in the file would be another one at the next start.
                    let text = match salted.map(|new| (write_over(&path, &text, &new), new)) {
                        Some((Ok(()), new)) => {
                            lines.push(format!(
                                "{CONFIG}: wrote a random salt; keep a copy and never change it"
                            ));
                            new
                        }
                        Some((Err(error), _)) => {
                            lines.push(format!("{CONFIG}: cannot write a salt: {error}"));
                            text
                        }
                        None => text,
                    };
                    gs_identity::parse(&text, &mut lines)
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => {
                    lines.push(format!("{CONFIG}: {error}"));
                    None
                }
            },
            None => None,
        };
        self.queries = self
            .config
            .as_ref()
            .map(|config| Arc::new(config.queries.clone()));
        for line in lines {
            cvars.log_mut().print(&format!("{line}\n"));
        }
    }
}

/// 32 characters from the OS random keys of the standard hasher.
fn random_salt() -> String {
    let key = RandomState::new();
    format!("{:016x}{:016x}", key.hash_one(0), key.hash_one(1))
}

/// Writes `new` over `old` in the file itself: that keeps its owner and rights,
/// and works where the file is a link or mounted on its own. An error puts `old` back.
fn write_over(path: &Path, old: &str, new: &str) -> io::Result<()> {
    let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
    let result = file
        .write_all(new.as_bytes())
        .and_then(|()| file.set_len(new.len() as u64))
        .and_then(|()| file.sync_all());
    if result.is_err() {
        let _ = file.rewind();
        let _ = file.write_all(old.as_bytes());
        let _ = file.set_len(old.len() as u64);
    }
    result
}

fn user_id(id: Id) -> UserId {
    let of = |valve: bool, account, form| UserId {
        idtype: if valve { IdType::Valve } else { IdType::Steam },
        account,
        form,
    };
    match id {
        Id::Account {
            valve,
            prefix,
            account,
        } => of(valve, Some(account), IdForm::Account(prefix)),
        Id::Lan { valve } => of(valve, None, IdForm::Lan),
        Id::Pending { valve } => of(valve, None, IdForm::default()),
        Id::Stars => of(false, None, IdForm::Stars),
        Id::Hltv => UserId {
            idtype: IdType::Local,
            account: None,
            form: IdForm::default(),
        },
    }
}

impl<G: GameDll + GameView> SignonServer<G> {
    /// Who a connecting client is. None with identity off; an error is what the client reads.
    pub(super) fn identify(
        &self,
        asked: steam::Asked,
        from: SocketAddrV4,
        userinfo: &[u8],
        packet: &[u8],
        ticket_len: usize,
    ) -> Result<Option<Known>, String> {
        let Some(config) = &self.identity.config else {
            return Ok(None);
        };
        if ticket_len >= STEAM_AUTH_BUF {
            return Err(format!(
                "STEAM certificate length error! {ticket_len}/{STEAM_AUTH_BUF}\n"
            ));
        }
        let ticket = &packet[packet.len().saturating_sub(ticket_len)..];
        let protocol = atoi(read_connect(packet).args.argv(1));
        // A plugin's check can let another protocol in; it is taken as the server's own.
        let protocol = if protocol == OLD_PROTOCOL {
            OLD_PROTOCOL
        } else {
            i32::from(PROTOCOL_VERSION)
        };
        let (kind, id, rule) = if let steam::Asked::Accepted(_) = asked {
            let rule = config.rule(Kind::Steam);
            // Its own id is pending until Steam approves it.
            let id = match rule {
                Rule::Own => Some(Id::Pending { valve: false }),
                Rule::OwnValve => Some(Id::Pending { valve: true }),
                rule => ruled(rule, *from.ip(), None),
            };
            (Kind::Steam, id, rule)
        } else {
            let given = Given {
                ticket,
                protocol,
                hid: info_value_for_key(userinfo, b"*HID"),
                hltv: info_value_for_key(userinfo, b"*hltv"),
                ip: *from.ip(),
            };
            let (kind, id) = recognise(config, &given).ok_or(NOT_ALLOWED)?;
            (kind, id, config.rule(kind))
        };
        let id = user_id(id.ok_or(NOT_ALLOWED)?);
        Ok(Some(Known {
            id,
            who: Who {
                kind,
                protocol: protocol as u8,
                confirmed: false,
                unconfirmed_admin: config.admin_by_unconfirmed_id,
            },
            // A bad serial's address id is unique although the kind's rule says `own`.
            unique: rule.unique() && id.account.is_some(),
        }))
    }

    /// Gives the clients already here the admin setting just read.
    pub(super) fn apply_identity(&mut self) {
        let allowed = self
            .identity
            .config
            .as_ref()
            .is_some_and(|config| config.admin_by_unconfirmed_id);
        for who in self.infos.iter_mut().filter_map(|info| info.who.as_mut()) {
            who.unconfirmed_admin = allowed;
        }
    }

    /// Whether as many players as may share an id have this one already.
    pub(super) fn id_taken(&self, known: &Known, reconnect: Option<usize>) -> bool {
        let limit = self
            .identity
            .config
            .as_ref()
            .map_or(0, |config| config.clients_per_id);
        if limit == 0 || !known.unique {
            return false;
        }
        let holders = (0..self.clients.len())
            .filter(|&slot| {
                Some(slot) != reconnect
                    && self.clients[slot].is_some()
                    && !self.infos[slot].fake
                    && self.infos[slot].who.is_some()
                    && self.infos[slot].id == known.id
            })
            .count();
        holders >= limit
    }

    /// Steam approved `account` for the client of `slot`: the id is its own unless the
    /// settings give Steam players another.
    pub(super) fn approve_id(&mut self, slot: usize, account: u32) {
        let rule = self
            .identity
            .config
            .as_ref()
            .map(|config| config.rule(Kind::Steam));
        let info = &mut self.infos[slot];
        match (&mut info.who, rule) {
            (Some(who), Some(rule)) => {
                if matches!(rule, Rule::Own | Rule::OwnValve) {
                    info.id.account = Some(account);
                    who.confirmed = true;
                }
            }
            _ => info.id.account = Some(account),
        }
    }
}
