//! The vote of the players for a map of the map cycle: the commands `listmaps` and `votemap`.

use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi};

use super::gameover::load_map_cycle;
use super::Rules;
use crate::entvars::atoi;
use crate::player::hud::{self, HUD_PRINTCENTER};
use crate::player::vote::{console, count_team_players, present};
use crate::player::{Ids, Player};

/// `MAX_VOTE_MAPS`.
pub(super) const MAX_VOTE_MAPS: usize = 100;

impl Rules {
    /// The `listmaps` command.
    pub(crate) fn list_maps_command(
        &self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        ent: u16,
    ) {
        let now = eng.time();
        let Some(player) = players.get_mut(&ent) else {
            return;
        };
        if now >= player.command_times.list_maps {
            player.command_times.list_maps = now + 0.3;
            self.display_maps(eng, ids, ent);
        }
    }

    /// The `votemap` command.
    pub(crate) fn vote_map_command(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        ent: u16,
        cmd: &str,
    ) {
        let now = eng.time();
        let Some(player) = players.get_mut(&ent) else {
            return;
        };
        if now < player.command_times.vote_map {
            return;
        }
        player.command_times.vote_map = now + 0.3;
        if now < player.next_vote_time {
            console(eng, ids, ent, "#Wait_3_Seconds", &[]);
            return;
        }
        let flags = CvarRef::Handle(self.cvars.vote_flags);
        if !eng.cvar_get_string(flags).contains('m') {
            hud::client_print(eng, ids, ent, HUD_PRINTCENTER, "#Command_Not_Available");
            return;
        }
        player.next_vote_time = now + 3.0;
        let team = player.team_index();
        if team == 0 {
            return;
        }
        if now < eng.cvar_get_float(CvarRef::Handle(self.cvars.votemap_min_time)) {
            console(eng, ids, ent, "#Cannot_Vote_Map", &[]);
            return;
        }
        let one = crate::cmd_arg(cmd, 1).filter(|_| crate::cmd_arg(cmd, 2).is_none());
        let vote = one.filter(|id| id.len() <= 5).map_or(0, |id| atoi(&id));
        let is_map = |eng: &mut dyn EngineApi| vote <= load_map_cycle(eng).items.len() as i32;
        if !(1..=MAX_VOTE_MAPS as i32).contains(&vote) || !is_map(eng) {
            self.display_maps(eng, ids, ent);
            console(eng, ids, ent, "#Game_votemap_usage", &[]);
            return;
        }
        if count_team_players(eng, players, team) < 2 {
            console(eng, ids, ent, "#Cannot_Vote_Need_More_People", &[]);
            return;
        }
        console(eng, ids, ent, "#Game_voted_for_map", &[&vote.to_string()]);
        if let Some(player) = players.get_mut(&ent) {
            self.take_back_map_vote(player.map_vote);
            player.map_vote = vote;
        }
        self.process_map_vote(eng, ids, players, ent, vote);
    }

    /// Takes one vote from the map with the number `vote`. 0 is no vote.
    pub(crate) fn take_back_map_vote(&mut self, vote: i32) {
        let votes = usize::try_from(vote - 1).ok();
        if let Some(votes) = votes.and_then(|i| self.map_votes.get_mut(i)) {
            *votes = (*votes - 1).max(0);
        }
    }

    fn process_map_vote(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        ent: u16,
        vote: i32,
    ) {
        let voters = present(eng, players).filter(|(_, p)| p.team_index() != 0);
        let (mut count, mut votes) = (0, 0);
        for (_, player) in voters {
            count += 1;
            votes += i32::from(player.map_vote == vote);
        }
        self.map_votes[vote as usize - 1] = votes;

        let cvar = CvarRef::Name("mp_mapvoteratio");
        let mut ratio = eng.cvar_get_float(cvar);
        if ratio > 1.0 {
            ratio = 1.0;
            eng.cvar_set_string(cvar, "1.0");
        } else if ratio < 0.35 {
            ratio = 0.35;
            eng.cvar_set_string(cvar, "0.35");
        }
        let required = if count > 2 {
            (f64::from(count) * f64::from(ratio) + 0.5) as i32
        } else {
            2
        };
        if votes < required {
            self.display_maps(eng, ids, ent);
            let required = required.to_string();
            console(eng, ids, ent, "#Game_required_votes", &[&required]);
        } else {
            self.map_is_voted(eng, ids, players, vote);
        }
    }

    /// DisplayMaps with a player: the maps of the cycle and their votes. Past the last number that
    /// can be voted for a map has none.
    fn display_maps(&self, eng: &mut dyn EngineApi, ids: &Ids, ent: u16) {
        for (i, item) in load_map_cycle(eng).items.iter().enumerate() {
            let votes = self.map_votes.get(i).copied().unwrap_or(0);
            let text = if votes == 1 { "#Vote" } else { "#Votes" };
            let params = [&*(i + 1).to_string(), &item.map, &votes.to_string()];
            console(eng, ids, ent, text, &params);
        }
    }

    /// DisplayMaps with a vote that passed: the server goes to the map, or stays 30 minutes more
    /// when it is the one that is on.
    fn map_is_voted(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        vote: i32,
    ) {
        let cycle = load_map_cycle(eng);
        let Some(item) = cycle.items.get(vote as usize - 1) else {
            return;
        };
        if item.map != eng.map_name() {
            eng.change_level(&item.map, None);
            return;
        }
        let cvar = CvarRef::Name("mp_timelimit");
        let limit = eng.cvar_get_float(cvar);
        if limit != 0.0 {
            eng.cvar_write_value(cvar, limit + 30.0);
            hud::text_msg_all(eng, ids, HUD_PRINTCENTER, "#Map_Vote_Extend", &[]);
        }
        self.reset_map_votes(eng, players);
    }

    fn reset_map_votes(&mut self, eng: &dyn EngineApi, players: &mut BTreeMap<u16, Player>) {
        for (&ent, player) in players.iter_mut() {
            if player.team_index() != 0 && !super::is_dormant(eng, ent) {
                player.map_vote = 0;
            }
        }
        self.map_votes = [0; MAX_VOTE_MAPS];
    }
}
