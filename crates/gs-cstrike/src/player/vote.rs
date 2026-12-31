//! The vote of a team to kick one of its players: the commands `vote` and `listplayers`.

use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};

use super::hud::{self, HUD_PRINTCENTER, HUD_PRINTCONSOLE};
use super::{Ids, Msg, Player};
use crate::entvars::atoi;
use crate::multiplay;

/// A vote that passed. The engine drops the player once the command has run, and
/// `count_is_done` does the rest of ProcessKickVote then.
#[derive(Clone, Copy)]
pub(crate) struct VotedOff {
    /// The player that goes.
    pub(crate) ent: u16,
    userid: i32,
    /// The m_iTeam that voted.
    team: u8,
}

/// The ClientPrint of one line for the console of `ent`.
pub(crate) fn console(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, text: &str, params: &[&str]) {
    let body = hud::text_msg_body(HUD_PRINTCONSOLE, text, params);
    eng.message(MsgDest::One(ent), ids.get(Msg::TextMsg), &body);
}

/// The players that are not dormant, in the order UTIL_FindEntityByClassname finds them.
pub(crate) fn present<'a>(
    eng: &'a dyn EngineApi,
    players: &'a BTreeMap<u16, Player>,
) -> impl Iterator<Item = (u16, &'a Player)> + 'a {
    let all = players.iter().map(|(&ent, player)| (ent, player));
    all.filter(|&(ent, _)| !multiplay::is_dormant(eng, ent))
}

fn list_players(eng: &mut dyn EngineApi, ids: &Ids, players: &BTreeMap<u16, Player>, current: u16) {
    let line = |(ent, _)| {
        let name = eng.ent(ent).map_or("", |v| v.netname.as_str());
        format!("\n{} : {name}", eng.player_userid(ent))
    };
    let lines: Vec<String> = present(eng, players).map(line).collect();
    for line in &lines {
        console(eng, ids, current, line, &[]);
    }
    console(eng, ids, current, "\n", &[]);
}

pub(crate) fn count_team_players(
    eng: &dyn EngineApi,
    players: &BTreeMap<u16, Player>,
    team: u8,
) -> i32 {
    let team = present(eng, players).filter(|(_, p)| p.team_index() == team);
    team.count() as i32
}

fn entity_from_userid(
    eng: &dyn EngineApi,
    players: &BTreeMap<u16, Player>,
    userid: i32,
) -> Option<u16> {
    let wanted =
        |&(ent, p): &(u16, &Player)| p.team_index() != 0 && eng.player_userid(ent) == userid;
    present(eng, players).find(wanted).map(|(ent, _)| ent)
}

/// The `listplayers` command.
pub(crate) fn list_players_command(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
) {
    let now = eng.time();
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    if now >= player.list_command_time {
        player.list_command_time = now + 0.3;
        list_players(eng, ids, players, ent);
    }
}

/// The `vote` command. Returns the player the team has voted off.
pub(crate) fn vote_command(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    vote_flags: CvarRef<'_>,
    ent: u16,
    cmd: &str,
) -> Option<VotedOff> {
    let now = eng.time();
    let player = players.get_mut(&ent)?;
    if now < player.vote_command_time {
        return None;
    }
    player.vote_command_time = now + 0.3;
    if now < player.next_vote_time {
        console(eng, ids, ent, "#Wait_3_Seconds", &[]);
        return None;
    }
    if !eng.cvar_get_string(vote_flags).contains('k') {
        hud::client_print(eng, ids, ent, HUD_PRINTCENTER, "#Command_Not_Available");
        return None;
    }
    player.next_vote_time = now + 3.0;
    let team = player.team_index();
    if team == 0 {
        return None;
    }
    let one = crate::cmd_arg(cmd, 1).filter(|_| crate::cmd_arg(cmd, 2).is_none());
    let userid = one
        .filter(|id| (1..=6).contains(&id.len()))
        .map_or(0, |id| atoi(&id));
    if userid <= 0 {
        list_players(eng, ids, players, ent);
        console(eng, ids, ent, "#Game_vote_usage", &[]);
        return None;
    }
    if count_team_players(eng, players, team) < 3 {
        console(eng, ids, ent, "#Cannot_Vote_With_Less_Than_Three", &[]);
        return None;
    }
    let id = userid.to_string();
    let Some(target) = entity_from_userid(eng, players, userid) else {
        list_players(eng, ids, players, ent);
        console(eng, ids, ent, "#Game_vote_player_not_found", &[&id]);
        return None;
    };
    if players[&target].team_index() != team {
        console(eng, ids, ent, "#Game_vote_players_on_your_team", &[]);
        return None;
    }
    if target == ent {
        console(eng, ids, ent, "#Game_vote_not_yourself", &[]);
        return None;
    }
    console(eng, ids, ent, "#Game_vote_cast", &[&id]);
    if let Some(player) = players.get_mut(&ent) {
        player.current_kick_vote = userid;
    }
    let vote = VotedOff {
        ent: target,
        userid,
        team,
    };
    process_kick_vote(eng, players, &vote).then_some(vote)
}

/// Returns whether the player is kicked. `count_is_done` has the end of it.
fn process_kick_vote(
    eng: &mut dyn EngineApi,
    players: &BTreeMap<u16, Player>,
    vote: &VotedOff,
) -> bool {
    let team_count = count_team_players(eng, players, vote.team);
    if team_count < 3 {
        return false;
    }
    let votes = present(eng, players).filter(|(_, p)| vote.counts(p));
    let votes = votes.count() as i32;
    let percent = CvarRef::Name("mp_kickpercent");
    let value = eng.cvar_get_float(percent);
    if value < 0.0 {
        eng.cvar_set_string(percent, "0.0");
    } else if value > 1.0 {
        eng.cvar_set_string(percent, "1.0");
    }
    let value = f64::from(eng.cvar_get_float(percent));
    let needed = (f64::from(team_count) * value + 0.5) as f32;
    if votes < needed as i32 {
        return false;
    }
    let id = vote.userid;
    eng.server_command(&format!("kick #{id} \"You have been voted off.\"\n"));
    eng.server_execute();
    true
}

impl VotedOff {
    /// Whether `player` is of the team that voted and votes for the same player.
    fn counts(&self, player: &Player) -> bool {
        player.team_index() == self.team && player.current_kick_vote == self.userid
    }

    /// The end of ProcessKickVote, when the player has gone and its name with it.
    pub(crate) fn count_is_done(
        &self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
    ) {
        hud::text_msg_all(eng, ids, HUD_PRINTCENTER, "#Game_kicked", &[""]);
        for (&ent, player) in players.iter_mut() {
            if self.counts(player) && !multiplay::is_dormant(eng, ent) {
                player.current_kick_vote = 0;
            }
        }
    }
}
