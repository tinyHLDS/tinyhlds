//! The team balance of RestartRound: BalanceTeams and the SwitchTeam it calls.

use std::collections::BTreeMap;

use gs_hooks::surface::{EngineApi, MsgDest};

use super::Rules;
use crate::bots::events::Deed;
use crate::bots::{self, profile::ProfileTeam, BotManager};
use crate::player::hud::{self, HUD_PRINTNOTIFY};
use crate::player::{death, location, Ids, ModelName, Player, Team, FL_PROXY};
use crate::FL_DORMANT;

/// Most players one BalanceTeams moves.
const MAX_SWAP: i32 = 4;

impl Rules {
    /// The bigger team gives half the difference, at most 4 players, to the other; a VIP map aims
    /// at 55% CT for an odd total. Each move takes the player of that team with the highest userid,
    /// the last to join. SwitchTeam counts the players again, so the unbalance check after it sees
    /// the new teams. m_bTeamBalanced is set around each SwitchTeam, but nothing in the original
    /// dlls reads it, so it is not kept.
    pub(super) fn balance_teams(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        bots: &mut BotManager,
        players: &mut BTreeMap<u16, Player>,
        hooks: &gs_hooks::CombatHooks,
    ) {
        hooks.balance_teams.dispatch(&mut (), eng, |_, eng| {
            self.balance_teams_port(eng, ids, bots, players, hooks)
        });
    }

    fn balance_teams_port(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        bots: &mut BotManager,
        players: &mut BTreeMap<u16, Player>,
        hooks: &gs_hooks::CombatHooks,
    ) {
        let total = self.num_ct + self.num_t;
        let (team, mut count) = if self.map.vip_zone {
            // The ratio of an assassination map.
            let want_ct = if total % 2 != 0 {
                (total as f32 * 0.55f32) as i32 + 1
            } else {
                total / 2
            };
            let want_t = total - want_ct;
            if self.num_ct < want_ct {
                (Team::Terrorist, want_ct - self.num_ct)
            } else if self.num_t < want_t {
                (Team::CounterTerrorist, want_t - self.num_t)
            } else {
                return;
            }
        } else if self.num_ct > self.num_t {
            (Team::CounterTerrorist, (self.num_ct - self.num_t) / 2)
        } else if self.num_t > self.num_ct {
            (Team::Terrorist, (self.num_t - self.num_ct) / 2)
        } else {
            return;
        };
        count = count.min(MAX_SWAP);
        for _ in 0..count {
            // The highest userid wins; a tie keeps the first in entity order.
            let mut highest = 0;
            let mut to_swap = None;
            for (&ent, player) in players.iter() {
                if eng.ent(ent).is_some_and(|v| v.flags & FL_DORMANT != 0) {
                    continue;
                }
                let user_id = eng.player_userid(ent);
                if self.can_switch_team(eng, hooks, ent, player, team) && user_id > highest {
                    highest = user_id;
                    to_swap = Some(ent);
                }
            }
            if let Some(ent) = to_swap {
                self.switch_team(eng, ids, bots, players, ent, hooks);
            }
        }
    }
}

impl Rules {
    pub(super) fn swap_all_players(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        bots: &mut BotManager,
        players: &mut BTreeMap<u16, Player>,
        hooks: &gs_hooks::CombatHooks,
    ) {
        let ents: Vec<u16> = players.keys().copied().collect();
        for ent in ents {
            // A dormant player has left, and an HLTV proxy stays out of the teams.
            if eng
                .ent(ent)
                .is_some_and(|v| v.flags & (FL_DORMANT | FL_PROXY) != 0)
            {
                continue;
            }
            self.switch_team(eng, ids, bots, players, ent, hooks);
        }
        std::mem::swap(&mut self.t_wins, &mut self.ct_wins);
        self.update_team_scores(eng, ids);
    }
}

/// The appearance SwitchTeam gives a player moving to `to`: each model's counterpart, else the new
/// team's first model. The CZero branches are not reached. Neither is the one for a skin of the bot
/// profiles: it looks the skin up by `m_iModelName`, which is 0 for such a skin, and no skin has
/// that number.
fn switched_model(to: Team, model: ModelName) -> (ModelName, &'static str) {
    match to {
        Team::Terrorist => match model {
            ModelName::Urban => (ModelName::Leet, "leet"),
            ModelName::Gign => (ModelName::Guerilla, "guerilla"),
            ModelName::Sas => (ModelName::Arctic, "arctic"),
            _ => (ModelName::Terror, "terror"),
        },
        Team::CounterTerrorist => match model {
            ModelName::Terror => (ModelName::Gsg9, "gsg9"),
            ModelName::Arctic => (ModelName::Sas, "sas"),
            ModelName::Guerilla => (ModelName::Gign, "gign"),
            _ => (ModelName::Urban, "urban"),
        },
    }
}

impl Rules {
    /// The VIP stays where it is.
    pub(crate) fn can_switch_team(
        &self,
        eng: &mut dyn EngineApi,
        hooks: &gs_hooks::CombatHooks,
        ent: u16,
        player: &Player,
        team: Team,
    ) -> bool {
        let number = match team {
            Team::Terrorist => 1,
            Team::CounterTerrorist => 2,
        };
        hooks
            .can_switch_team
            .dispatch(&mut (), eng, ent, number, |_, _, _, number| {
                let asked = match number {
                    1 => Some(Team::Terrorist),
                    2 => Some(Team::CounterTerrorist),
                    _ => None,
                };
                self.can_switch_team_port(ent, player, asked)
            })
    }

    /// The VIP stays where it is.
    fn can_switch_team_port(&self, ent: u16, player: &Player, team: Option<Team>) -> bool {
        team.is_some() && player.team == team && Some(ent) != self.vip
    }

    /// switch_team: the function below, under its chain.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn switch_team(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        bots: &mut BotManager,
        players: &mut BTreeMap<u16, Player>,
        ent: u16,
        hooks: &gs_hooks::CombatHooks,
    ) {
        hooks
            .switch_team
            .dispatch(&mut (), eng, ent, |_, eng, a_player| {
                self.switch_team_port(eng, ids, bots, players, a_player, hooks)
            })
    }

    /// The player goes to the other team with the counterpart model in its userinfo (pev->model
    /// is not set), TeamInfo goes to everyone, its score state to every player, and the
    /// `#Game_join_*_auto` notice to every client. A defuser is removed. Then the log line. A bot
    /// whose profile is for the old team only is kicked, and the players are counted again.
    fn switch_team_port(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        bots: &mut BotManager,
        players: &mut BTreeMap<u16, Player>,
        ent: u16,
        hooks: &gs_hooks::CombatHooks,
    ) {
        let Some(player) = players.get_mut(&ent) else {
            return;
        };
        let old_team = player.team_index();
        let new_name = match player.team {
            Some(Team::CounterTerrorist) => {
                player.team = Some(Team::Terrorist);
                let (model, name) = switched_model(Team::Terrorist, player.model);
                player.model = model;
                Some(name)
            }
            Some(Team::Terrorist) => {
                player.team = Some(Team::CounterTerrorist);
                let (model, name) = switched_model(Team::CounterTerrorist, player.model);
                player.model = model;
                Some(name)
            }
            None => None,
        };
        let new_team = player.team_index();
        let has_defuser = player.has_defuser;
        // STRING(pev->netname), which the notice and the log line read.
        let netname = player.netname.clone();
        let current = eng.info_key_value(ent, "model");
        death::set_client_user_info_model(eng, ent, &current, new_name, hooks);
        hud::team_info(eng, ids, MsgDest::All, ent, new_team);
        bots.on_player_event(
            hooks,
            eng,
            ent,
            Deed::Silent {
                event: crate::bots::events::event::PLAYER_CHANGED_TEAM,
                other: None,
            },
        );
        location::update(eng, ids, bots, players, ent, true);
        if new_team != 0 {
            crate::rules::broadcast_score(eng, ids, ent, players, hooks);
        }
        // The notice names an unnamed player "<unconnected>".
        let name = if netname.is_empty() {
            "<unconnected>"
        } else {
            netname.as_str()
        };
        let notice = if new_team == 1 {
            "#Game_join_terrorist_auto"
        } else {
            "#Game_join_ct_auto"
        };
        hud::text_msg_all(eng, ids, HUD_PRINTNOTIFY, notice, &[name]);
        if has_defuser {
            crate::thighpack::remove_defuser(eng, players, ids, ent);
        }
        // The log line prints the netname as it is, "" when unnamed, with the old team.
        let who = crate::log_name_id(eng, ent, &netname);
        crate::util_log_printf(
            eng,
            format!(
                "\"{who}<{}>\" joined team \"{}\" (auto)\n",
                crate::get_team(old_team),
                crate::get_team(new_team)
            ),
        );
        let is_bot = players
            .get(&ent)
            .is_some_and(|p| crate::questions::asked_bot(hooks, eng, ent, p));
        let player = players.get(&ent);
        let side = match player.and_then(|p| p.team) {
            Some(Team::Terrorist) => Some(ProfileTeam::Terrorist),
            Some(Team::CounterTerrorist) => Some(ProfileTeam::Ct),
            None => None,
        };
        let bot = player.filter(|_| is_bot).and_then(|p| p.bot.as_deref());
        if let (Some(side), Some(bot)) = (side, bot) {
            if !bot.profile.is_valid_for_team(side) {
                bots::util::kick(eng, &netname);
            }
        }
        self.initialize_player_counts(eng, players);
    }
}
