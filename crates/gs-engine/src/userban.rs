//! Users by their id: the text of an id, and the banid, removeid, listid and writeid commands.
//!
//! The original asks the list when Steam approves a ticket (SV_FilterUser). Without Steam an id is
//! known only where a plugin says it, and the list is asked then, as the client joins.

use gs_hooks::surface::CvarRef;
use gs_proto::strtools::{atof, atoi};
use gs_proto::text::Text as _;

use crate::cmd::{file_extension, Args, Env};
use crate::cmd::{with_engine, GameFn};
use crate::connect::IdType;
use crate::cvars::Cvars;
use crate::hashpak::default_extension;
use crate::ipfilter::{ban_end, fixed, lock, minutes_left, print_ban, write_list, MAX_NAME};
use crate::spawn::EngineHooks;
use crate::svcmd::{cut_bytes, has_prefix_ignore_case, KickRequest, PlayerRow};

/// MAX_USERFILTERS.
const MAX_USERFILTERS: usize = 32768;

/// The id of a user (USERID_t): its kind, and for a Steam or Valve id the number of the account.
/// None is the `m_SteamID` of 0: an id that is not known yet, or that was not a valid one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UserId {
    pub idtype: IdType,
    pub account: Option<u32>,
    pub form: IdForm,
}

/// What the text of a Steam or Valve id says besides the account. Only `identity.toml` gives
/// anything but `Account(0)`, and a comparison of ids never looks at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdForm {
    /// `_p:a:b`, with this `p`. 0 is Steam's own.
    Account(u8),
    /// `_ID_LAN`.
    Lan,
    /// `_666:88:666`.
    Stars,
}

impl Default for IdForm {
    fn default() -> Self {
        Self::Account(0)
    }
}

impl UserId {
    /// `lan` is `sv_lan`, which hides every id. Nobody here has an address of the loopback kind.
    pub fn text(&self, lan: bool) -> String {
        let kind = match self.idtype {
            IdType::Steam => "STEAM",
            IdType::Valve => "VALVE",
            IdType::Local => return "HLTV".into(),
            IdType::Unknown => return "UNKNOWN".into(),
        };
        match self.account {
            _ if lan || self.form == IdForm::Lan => format!("{kind}_ID_LAN"),
            _ if self.form == IdForm::Stars => format!("{kind}_666:88:666"),
            None => format!("{kind}_ID_PENDING"),
            Some(account) => {
                let prefix = match self.form {
                    IdForm::Account(prefix) => prefix,
                    _ => 0,
                };
                format!("{kind}_{prefix}:{}:{}", account % 2, account / 2)
            }
        }
    }

    fn parse(text: &[u8]) -> Self {
        if text.len() < 7 {
            return Self::default();
        }
        let (kind, number) = text.split_at(6);
        let steam = kind.eq_ignore_ascii_case(b"STEAM_");
        Self {
            idtype: if steam { IdType::Steam } else { IdType::Valve },
            account: parse_account(&number[..number.len().min(127)]),
            form: IdForm::default(),
        }
    }

    /// On a LAN server the texts say no number, so all ids of a kind are the same one.
    fn is(&self, other: &UserId, lan: bool) -> bool {
        self.idtype == other.idtype
            && matches!(self.idtype, IdType::Steam | IdType::Valve)
            && (lan || self.account == other.account)
    }
}

/// AUTH_IDTYPE_* of a user id, as the hooks of the ids take it.
fn kind_number(kind: IdType) -> u8 {
    match kind {
        IdType::Unknown => 0,
        IdType::Steam => 1,
        IdType::Valve => 2,
        IdType::Local => 3,
    }
}

/// The id that a hook's values say. A number that names no kind is `Unknown`.
fn id_of(kind: u8, known: bool, account: u32) -> UserId {
    UserId {
        idtype: match kind {
            1 => IdType::Steam,
            2 => IdType::Valve,
            3 => IdType::Local,
            _ => IdType::Unknown,
        },
        account: known.then_some(account),
        form: IdForm::default(),
    }
}

impl EngineHooks {
    /// SV_GetIDString, through its chain.
    pub(crate) fn id_text(&self, id: &UserId, lan: bool) -> String {
        self.get_id_string.dispatch(
            &mut (),
            kind_number(id.idtype),
            id.account.is_some(),
            id.account.unwrap_or(0),
            // The hooks see no form, so the one of the id that was asked about stays.
            |_, kind, known, account| {
                let form = id.form;
                UserId {
                    form,
                    ..id_of(kind, known, account)
                }
                .text(lan)
            },
        )
    }

    /// SV_CompareUserID, through its chain.
    pub(crate) fn same_user(&self, id: &UserId, other: &UserId, lan: bool) -> bool {
        self.compare_user_id.dispatch(
            &mut (),
            kind_number(id.idtype),
            id.account.is_some(),
            id.account.unwrap_or(0),
            kind_number(other.idtype),
            other.account.is_some(),
            other.account.unwrap_or(0),
            |_, kind, known, account, kind2, known2, account2| {
                id_of(kind, known, account).is(&id_of(kind2, known2, account2), lan)
            },
        )
    }
}

/// `id_text` for a console command, which reaches the chains through the server. Without a
/// map there is no plugin, and no chain.
pub(crate) fn id_text(
    game: &mut Option<GameFn<'_>>,
    cvars: &mut Cvars,
    id: &UserId,
    lan: bool,
) -> String {
    let mut text = None;
    with_engine(game, cvars, &mut |chains| {
        text = Some(chains.hooks.id_text(id, lan));
    });
    text.unwrap_or_else(|| id.text(lan))
}

/// `same_user` for a console command.
fn same_user(
    game: &mut Option<GameFn<'_>>,
    cvars: &mut Cvars,
    id: &UserId,
    other: &UserId,
    lan: bool,
) -> bool {
    let mut same = None;
    with_engine(game, cvars, &mut |chains| {
        same = Some(chains.hooks.same_user(id, other, lan));
    });
    same.unwrap_or_else(|| id.is(other, lan))
}

/// The account of `instance:half:number`, which may start with a `STEAM_` of its own.
fn parse_account(text: &[u8]) -> Option<u32> {
    let mut rest = text;
    if has_prefix_ignore_case(rest, b"STEAM_") {
        rest = &rest[6..];
    }
    let instance = scan_unsigned(&mut rest)? as u16;
    rest = rest.strip_prefix(b":")?;
    let half = scan_unsigned(&mut rest)?;
    // An instance of 1 may come without the last number.
    let number = match rest
        .strip_prefix(b":")
        .map(|mut r| (scan_unsigned(&mut r), r))
    {
        Some((Some(_), [_, ..])) => return None,
        Some((Some(number), [])) => number,
        _ if instance == 1 => 0,
        _ => return None,
    };
    Some(number.wrapping_mul(2).wrapping_add(half))
}

/// The `%u` of scanf on a 32 bit system: white space, a sign and digits. A number that is too
/// large becomes the largest, and a negative one wraps.
fn scan_unsigned(text: &mut &[u8]) -> Option<u32> {
    let is_space = |c: &u8| c.is_ascii_whitespace() || *c == 0x0b;
    let start = text.iter().position(|c| !is_space(c))?;
    let mut rest = &text[start..];
    let negative = rest[0] == b'-';
    if matches!(rest[0], b'-' | b'+') {
        rest = &rest[1..];
    }
    let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let number = gs_proto::text::decode(&rest[..digits]).parse::<u32>();
    *text = &rest[digits..];
    Some(match number {
        Ok(n) if negative => n.wrapping_neg(),
        n => n.unwrap_or(u32::MAX),
    })
}

/// One ban of an id (userfilter_t).
#[derive(Clone, Copy, Debug)]
pub struct UserFilter {
    id: UserId,
    /// Minutes, 0 for permanent.
    ban_time: f32,
    /// Clock time the ban ends, 0 for permanent. Only SV_FilterUser reads it.
    pub ban_end: f32,
}

/// `userfilters`.
pub type UserFilters = Vec<UserFilter>;

/// Whether a ban of `users` names the id of `text`. A ban that ran out goes.
/// What sv_filterban makes of it is the caller's.
pub(crate) fn filtered(
    hooks: &EngineHooks,
    users: &mut UserFilters,
    text: &str,
    lan: bool,
    realtime: f64,
) -> bool {
    let id = UserId::parse(&text.raw());
    users.retain(|f| f.ban_end == 0.0 || f64::from(f.ban_end) > realtime);
    users.iter().rev().any(|f| hooks.same_user(&id, &f.id, lan))
}

/// Whether a client that just joined with the id `text` is to be refused. Only the id of an
/// account is asked about, so a server where no id is known refuses nobody.
pub(crate) fn refused(
    hooks: &EngineHooks,
    users: &mut UserFilters,
    text: &str,
    cvars: &Cvars,
    realtime: f64,
) -> bool {
    let account = text
        .strip_prefix("STEAM_")
        .or_else(|| text.strip_prefix("VALVE_"))
        .is_some_and(|rest| {
            let number = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
            rest.split(':').count() == 3 && rest.split(':').all(number)
        });
    let banning = cvars.float(CvarRef::Name("sv_filterban")) != 0.0;
    // With sv_filterban 0 the list names those who may join.
    account && filtered(hooks, users, text, lan(cvars), realtime) == banning
}

/// Whether `sv_lan` is on, so that no id shows.
pub(crate) fn lan(cvars: &Cvars) -> bool {
    cvars.float(CvarRef::Name("sv_lan")) != 0.0
}

const BANID_USAGE: &str = "Usage:  banid <minutes> <uniqueid or #userid> { kick }\n\
                           Use 0 minutes for permanent\n";

pub fn banid(env: &mut Env, args: &Args) {
    if !(3..=8).contains(&args.argc()) {
        env.out.push_str(BANID_USAGE);
        return;
    }
    let Some(sv) = env.sv.as_deref_mut() else {
        return;
    };
    let lan = lan(env.cvars);
    let mut ban_time = atof(args.argv(1));
    if ban_time < 0.01 {
        ban_time = 0.0;
    }
    let first = &args.argv(2)[..args.argv(2).len().min(63)];
    let last = args.argv(args.argc() - 1);
    let kick = args.argc() > 3 && last.eq_ignore_ascii_case(b"kick");

    let here = |p: &&PlayerRow| !p.fake;
    let mut players = sv.players.iter().filter(here);
    let id = if let Some(number) = first.strip_prefix(b"#") {
        let number = if number.is_empty() {
            args.argv(3)
        } else {
            number
        };
        let userid = atoi(number) as u32;
        let Some(player) = players.find(|p| p.userid == userid) else {
            env.out
                .push_str(&format!("SV_BanId_f:  Couldn't find #userid {userid}\n"));
            return;
        };
        player.id
    } else {
        let mut text = first.to_vec();
        if is_id_text(first) {
            // The tokenizer splits `STEAM_0:1:2` at the colons.
            text = [args.argv(2), args.argv(4), args.argv(6)].join(&b':');
            text.truncate(62);
        }
        players
            .find(|p| {
                id_text(&mut env.game, env.cvars, &p.id, lan)
                    .raw()
                    .eq_ignore_ascii_case(&text)
            })
            .map_or_else(|| UserId::parse(&text), |p| p.id)
    };

    let filter = UserFilter {
        id,
        ban_time,
        ban_end: ban_end(ban_time, sv.clock),
    };
    {
        let mut list = lock(&sv.filters);
        match list
            .users
            .iter()
            .position(|f| same_user(&mut env.game, env.cvars, &f.id, &id, lan))
        {
            Some(old) => list.users[old] = filter,
            None if list.users.len() >= MAX_USERFILTERS => {
                env.out.push_str("SV_BanId_f:  User filter list is full\n");
                return;
            }
            None => list.users.push(filter),
        }
    }
    let time = if ban_time == 0.0 {
        "permanently".to_string()
    } else {
        format!("for {} minutes", fixed(ban_time, 2))
    };

    if !kick {
        let id = id_text(&mut env.game, env.cvars, &id, lan);
        let line = format!("Ban: \"<><{id}><>\" was banned \"{time}\" by \"Console\"\n");
        print_ban(env.cvars, env.out, &line);
        return;
    }
    let Some(player) = sv
        .players
        .iter()
        .filter(here)
        .find(|p| same_user(&mut env.game, env.cvars, &p.id, &id, lan))
    else {
        return;
    };
    let id = id_text(&mut env.game, env.cvars, &player.id, lan);
    let (name, userid) = (&player.name, player.userid);
    let line = format!(
        "Ban: \"{name}<{userid}><{id}><>\" was kicked and banned \"{time}\" by \"Console\"\n"
    );
    print_ban(env.cvars, env.out, &line);
    let slot = player.slot;
    sv.kicks.push(KickRequest {
        slot,
        reason: format!("Kicked and banned {time}"),
        print: Some(format!(
            "You have been kicked and banned {time} by the server op.\n"
        )),
    });
}

/// Whether `text` starts as an id that the tokenizer splits at its colons.
pub(crate) fn is_id_text(text: &[u8]) -> bool {
    has_prefix_ignore_case(text, b"STEAM_") || has_prefix_ignore_case(text, b"VALVE_")
}

/// The id is the rest of the line as it is: a quote or the newline of an rcon packet is a part
/// of it, so `removeid STEAM_0:1:2` finds nothing over rcon, as in the original.
pub fn removeid(env: &mut Env, args: &Args) {
    let out = &mut *env.out;
    if !matches!(args.argc(), 2 | 6) {
        out.push_str("Usage:  removeid <uniqueid | #slotnumber>\n");
        return;
    }
    let Some(sv) = env.sv.as_deref() else {
        return;
    };
    let lan = lan(env.cvars);
    let users = &mut lock(&sv.filters).users;
    let wanted = args.args();
    if let Some(slot) = wanted.strip_prefix(b"#") {
        let slot = atoi(slot);
        if slot <= 0 || slot as usize > users.len() {
            out.push_str(&format!("SV_RemoveId_f:  invalid slot #{slot}\n"));
            return;
        }
        let id = users.remove(slot as usize - 1).id;
        let id = id_text(&mut env.game, env.cvars, &id, lan);
        let wanted = gs_proto::text::decode(wanted);
        out.push_str(&format!("UserID filter removed for {wanted}, id {id}\n"));
        return;
    }
    let id = id_text(&mut env.game, env.cvars, &UserId::parse(wanted), lan);
    let found = users
        .iter()
        .position(|f| id_text(&mut env.game, env.cvars, &f.id, lan) == id);
    if let Some(i) = found {
        users.remove(i);
        out.push_str(&format!("UserID filter removed for {id}\n"));
    } else {
        out.push_str(&format!("removeid: couldn't find {id}\n"));
    }
}

pub fn listid(env: &mut Env, _args: &Args) {
    let Some(sv) = env.sv.as_deref() else {
        return;
    };
    let lan = lan(env.cvars);
    let users = &lock(&sv.filters).users;
    if users.is_empty() {
        env.out.push_str("UserID filter list: empty\n");
        return;
    }
    env.out
        .push_str(&format!("UserID filter list: {} entries\n", users.len()));
    for (i, f) in users.iter().enumerate() {
        let id = id_text(&mut env.game, env.cvars, &f.id, lan);
        let time = minutes_left(f.ban_time);
        env.out.push_str(&format!("{} {id} : {time}\n", i + 1));
    }
}

/// Writes the permanent bans to the file of `bannedcfgfile`.
pub fn writeid(env: &mut Env, _args: &Args) {
    let Some(sv) = env.sv.as_deref() else {
        return;
    };
    let name = env.cvars.string(CvarRef::Name("bannedcfgfile"));
    if name.starts_with('/') || name.contains([':', '\\']) || name.contains("..") {
        env.out.push_str(&format!(
            "Couldn't open {name} (contains illegal characters).\n"
        ));
        return;
    }
    let name = default_extension(&cut_bytes(name, MAX_NAME), ".cfg");
    if !file_extension(&name.raw()).eq_ignore_ascii_case(b"cfg") {
        env.out.push_str(&format!(
            "Couldn't open {name} (wrong file extension, must be .cfg).\n"
        ));
        return;
    }
    let lan = lan(env.cvars);
    let mut text = String::new();
    for f in lock(&sv.filters).users.iter().filter(|f| f.ban_time == 0.0) {
        let id = id_text(&mut env.game, env.cvars, &f.id, lan);
        text.push_str(&format!("banid 0.0 {id}\n"));
    }
    write_list(env.files, env.out, &name, &text);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The texts of SV_GetIDString without `sv_lan`, for ids as Steam_StringToSteamID reads them.
    #[test]
    fn a_banned_id_is_filtered_until_the_ban_ends() {
        let ban = |text: &[u8], ban_end| UserFilter {
            id: UserId::parse(text),
            ban_time: 0.0,
            ban_end,
        };
        let mut users = vec![ban(b"STEAM_0:1:2", 0.0), ban(b"STEAM_0:1:3", 10.0)];
        let hooks = EngineHooks::default();
        let hit = |users: &mut UserFilters, id, now| filtered(&hooks, users, id, false, now);
        assert!(hit(&mut users, "STEAM_0:1:2", 5.0));
        assert!(hit(&mut users, "STEAM_0:1:3", 5.0));
        assert!(!hit(&mut users, "STEAM_0:1:4", 5.0));
        assert!(!hit(&mut users, "STEAM_0:1:3", 10.0));
        assert_eq!(users.len(), 1, "the ban that ran out goes");
    }

    #[test]
    fn an_id_is_read_and_written_as_the_reference_does() {
        for (text, want) in [
            ("STEAM_", "UNKNOWN"),
            ("STEAM_0", "STEAM_ID_PENDING"),
            ("steam_0:1:2", "STEAM_0:1:2"),
            ("STEAM_0:1:2x", "STEAM_ID_PENDING"),
            ("STEAM_0:0:0", "STEAM_0:0:0"),
            ("STEAM_0:3:2", "STEAM_0:1:3"),
            ("STEAM_0:1", "STEAM_ID_PENDING"),
            ("STEAM_1:5", "STEAM_0:1:2"),
            ("STEAM_1:5:x", "STEAM_0:1:2"),
            ("STEAM_65537:5", "STEAM_0:1:2"),
            ("STEAM_STEAM_0:1:2", "STEAM_0:1:2"),
            ("STEAM_0: 1:+2", "STEAM_0:1:2"),
            ("STEAM_0:-1:0", "STEAM_0:1:2147483647"),
            ("STEAM_0:0:99999999999", "STEAM_0:0:2147483647"),
            ("VALVE_0:1:2", "VALVE_0:1:2"),
            ("anything else", "VALVE_ID_PENDING"),
        ] {
            assert_eq!(UserId::parse(text.as_bytes()).text(false), want, "{text}");
        }
        let id = UserId::parse(b"STEAM_0:1:2");
        assert_eq!(id.text(true), "STEAM_ID_LAN");
        assert_eq!(UserId::parse(b"abcdefg").text(true), "VALVE_ID_LAN");
        // With sv_lan on, all Steam ids are one.
        let other = UserId::parse(b"STEAM_0:1:3");
        assert!(id.is(&other, true) && !id.is(&other, false));
        assert!(!UserId::default().is(&UserId::default(), true));
    }
}
