//! The round-end messages and the time-out round ends of CHalfLifeMultiplay.

use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, EntField, MsgDest};
use gs_hooks::CombatHooks;

use super::death::{DRC_CMD_EVENT, SVC_DIRECTOR};
use super::money::mark_living_players;
use super::{RoundNews, Rules, WinStatus};
use crate::hostage::RR_ALL_HOSTAGES_RESCUED;
use crate::player::hud::{self, HUD_PRINTCENTER};
use crate::player::{Ids, Msg, Player, Team};
use crate::util_log_printf;

/// ScenarioEventEndRound: what ends a round.
pub(crate) mod event {
    pub(crate) const TARGET_BOMB: i32 = 1;
    pub(crate) const VIP_ESCAPED: i32 = 2;
    pub(crate) const VIP_ASSASSINATED: i32 = 3;
    pub(crate) const TERRORISTS_ESCAPED: i32 = 4;
    pub(crate) const CTS_PREVENT_ESCAPE: i32 = 5;
    pub(crate) const ESCAPING_TERRORISTS_NEUTRALIZED: i32 = 6;
    pub(crate) const BOMB_DEFUSED: i32 = 7;
    pub(crate) const CTS_WIN: i32 = 8;
    pub(crate) const TERRORISTS_WIN: i32 = 9;
    pub(crate) const END_DRAW: i32 = 10;
    pub(crate) const ALL_HOSTAGES_RESCUED: i32 = 11;
    pub(crate) const TARGET_SAVED: i32 = 12;
    pub(crate) const HOSTAGE_NOT_RESCUED: i32 = 13;
    pub(crate) const TERRORISTS_NOT_ESCAPED: i32 = 14;
    pub(crate) const VIP_NOT_ESCAPED: i32 = 15;
    pub(crate) const GAME_COMMENCE: i32 = 16;
    pub(crate) const GAME_RESTART: i32 = 17;
    pub(crate) const GAME_OVER: i32 = 18;
}

/// The team money of Target_Saved.
const REWARD_TARGET_BOMB_SAVED: i32 = 3250;
/// The team money of Hostage_NotRescued.
const REWARD_HOSTAGE_NOT_RESCUED: i32 = 3250;
/// The team money of VIP_NotEscaped.
const REWARD_VIP_NOT_ESCAPED: i32 = 3250;
/// The team money of VIP_Escaped and VIP_Died.
const REWARD_VIP_ESCAPED: i32 = 3500;
const REWARD_VIP_ASSASSINATED: i32 = 3250;
/// The escape-map team rewards.
const REWARD_TERRORISTS_ESCAPED: i32 = 3150;
const REWARD_CTS_PREVENT_ESCAPE: i32 = 3500;
const REWARD_ESCAPING_TERRORISTS_NEUTRALIZED: i32 = 3250;
/// DRC_FLAG_FINAL.
const DRC_FLAG_FINAL: i32 = 1 << 9;
/// The team money of a Terrorist win and of a CT win.
const REWARD_TERRORISTS_WIN: i32 = 3000;
const REWARD_CTS_WIN: i32 = 3000;
/// The team money of the bomb round ends: REWARD_TARGET_BOMB (RR_TARGET_BOMB, the Terrorists'
/// reward for an explosion), REWARD_BOMB_DEFUSED (the CTs' reward, RR_BOMB_DEFUSED),
/// REWARD_BOMB_PLANTED (the Terrorists' reward for a defused plant, RR_BOMB_PLANTED) and
/// REWARD_BOMB_EXPLODED (the Terrorists' reward for killing all CTs, RR_BOMB_EXPLODED).
const REWARD_TARGET_BOMB: i32 = 3500;
const REWARD_BOMB_DEFUSED: i32 = 3250;
const REWARD_BOMB_PLANTED: i32 = 800;
const REWARD_BOMB_EXPLODED: i32 = 3250;

/// A radio sentence to every client, as a
/// SendAudio with the sender byte 0, the "%!MRAD_" sentence name and PITCH_NORM 100.
pub(crate) fn broadcast(eng: &mut dyn EngineApi, ids: &Ids, sentence: &str) {
    let mut body = vec![0];
    body.extend_from_slice(&format!("%!MRAD_{sentence}").raw());
    body.push(0);
    body.extend_from_slice(&100i16.to_le_bytes());
    eng.message(MsgDest::Broadcast, ids.get(Msg::SendAudio), &body);
}

/// `m_iAccountCT += (1 - m_flEscapeRatio) * reward`: the sum is cut before it is rounded, and the
/// conversion makes a NaN ratio INT_MIN.
fn escape_reward(account: i32, ratio: f32, reward: i32) -> i32 {
    crate::maprules::c_int(f64::from(account) + (1.0 - f64::from(ratio)) * f64::from(reward))
}

impl Rules {
    /// OnRoundEnd_Intercept with GetRoundRestartDelay, the call of every round end of the game.
    /// `true` when the round ended.
    pub(crate) fn round_end(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        hooks: &CombatHooks,
        status: WinStatus,
        event: i32,
    ) -> bool {
        let delay = eng.cvar_get_float(CvarRef::Handle(self.cvars.round_restart_delay));
        self.round_end_after(eng, ids, players, hooks, status, event, delay)
    }

    /// The RoundEnd chain, with the next round `delay` seconds after the end.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn round_end_after(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        hooks: &CombatHooks,
        status: WinStatus,
        event: i32,
        delay: f32,
    ) -> bool {
        hooks.round_end.dispatch(
            &mut (),
            eng,
            status as i32,
            event,
            delay,
            |_, eng, _, event, delay| self.on_round_end(hooks, eng, ids, players, event, delay),
        )
    }

    /// The event picks the function which ends the round. An event without one ends nothing.
    fn on_round_end(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        event: i32,
        delay: f32,
    ) -> bool {
        // m_flEscapeRatio of PrisonRoundEndCheck.
        let ratio = (f64::from(self.have_escaped) / f64::from(self.num_escapers)) as f32;
        match event {
            event::TARGET_BOMB => self.target_bombed(hooks, eng, ids, players, delay),
            event::VIP_ESCAPED => self.vip_escaped(hooks, eng, ids, players, delay),
            event::VIP_ASSASSINATED => self.vip_died(hooks, eng, ids, players, delay),
            event::TERRORISTS_ESCAPED => self.prison_escaped(hooks, eng, ids, players, delay),
            event::CTS_PREVENT_ESCAPE => {
                self.prison_prevent_escape(hooks, eng, ids, players, ratio, delay)
            }
            event::ESCAPING_TERRORISTS_NEUTRALIZED => {
                self.prison_neutralized(hooks, eng, ids, players, ratio, delay)
            }
            event::BOMB_DEFUSED => self.target_defused(hooks, eng, ids, players, delay),
            event::CTS_WIN => self.round_cts(hooks, eng, ids, players, delay),
            event::TERRORISTS_WIN => self.round_ts(hooks, eng, ids, players, delay),
            event::END_DRAW => self.round_draw(hooks, eng, ids, players, delay),
            event::ALL_HOSTAGES_RESCUED => self.hostage_rescue(hooks, eng, ids, players, delay),
            event::TARGET_SAVED => self.target_saved(hooks, eng, ids, players, delay),
            event::HOSTAGE_NOT_RESCUED => self.hostage_not_rescued(hooks, eng, ids, players, delay),
            event::TERRORISTS_NOT_ESCAPED => {
                self.prison_not_escaped(hooks, eng, ids, players, delay)
            }
            event::VIP_NOT_ESCAPED => self.vip_not_escaped(hooks, eng, ids, players, delay),
            event::GAME_COMMENCE => return self.game_commence(hooks, eng, ids, players, delay),
            event::GAME_RESTART => {
                let now = eng.time();
                self.restart_round_check(eng, ids, delay, now);
            }
            event::GAME_OVER => self.round_over(hooks, eng, ids, players, delay),
            _ => return false,
        }
        true
    }

    fn prison_escaped(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        delay: f32,
    ) {
        broadcast(eng, ids, "terwin");
        self.account_t += REWARD_TERRORISTS_ESCAPED;
        if !self.needed_players {
            self.t_wins += 1;
            self.update_team_scores(eng, ids);
        }
        self.end_round_message(
            hooks,
            eng,
            ids,
            players,
            "#Terrorists_Escaped",
            Some(Team::Terrorist),
        );
        self.terminate_round(eng.time(), delay, WinStatus::Terrorists);
    }

    fn prison_prevent_escape(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        ratio: f32,
        delay: f32,
    ) {
        broadcast(eng, ids, "ctwin");
        self.account_ct = escape_reward(self.account_ct, ratio, REWARD_CTS_PREVENT_ESCAPE);
        if !self.needed_players {
            self.ct_wins += 1;
            self.update_team_scores(eng, ids);
        }
        self.end_round_message(
            hooks,
            eng,
            ids,
            players,
            "#CTs_PreventEscape",
            Some(Team::CounterTerrorist),
        );
        self.terminate_round(eng.time(), delay, WinStatus::Cts);
    }

    fn prison_neutralized(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        ratio: f32,
        delay: f32,
    ) {
        broadcast(eng, ids, "ctwin");
        self.account_ct = escape_reward(
            self.account_ct,
            ratio,
            REWARD_ESCAPING_TERRORISTS_NEUTRALIZED,
        );
        if !self.needed_players {
            self.ct_wins += 1;
            self.update_team_scores(eng, ids);
        }
        self.end_round_message(
            hooks,
            eng,
            ids,
            players,
            "#Escaping_Terrorists_Neutralized",
            Some(Team::CounterTerrorist),
        );
        self.terminate_round(eng.time(), delay, WinStatus::Cts);
    }

    fn vip_escaped(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        delay: f32,
    ) {
        broadcast(eng, ids, "ctwin");
        self.account_ct += REWARD_VIP_ESCAPED;
        if !self.needed_players {
            self.ct_wins += 1;
            self.update_team_scores(eng, ids);
        }
        // The director's event of the VIP's escape, priority 15 and final.
        let mut body = vec![9, DRC_CMD_EVENT];
        body.extend((self.vip.unwrap_or_default() as i16).to_le_bytes());
        body.extend(0i16.to_le_bytes());
        body.extend((15 | DRC_FLAG_FINAL).to_le_bytes());
        eng.message(MsgDest::Spec, SVC_DIRECTOR, &body);
        self.end_round_message(
            hooks,
            eng,
            ids,
            players,
            "#VIP_Escaped",
            Some(Team::CounterTerrorist),
        );
        self.terminate_round(eng.time(), delay, WinStatus::Cts);
    }

    fn vip_died(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        delay: f32,
    ) {
        broadcast(eng, ids, "terwin");
        self.account_t += REWARD_VIP_ASSASSINATED;
        if !self.needed_players {
            self.t_wins += 1;
            self.update_team_scores(eng, ids);
        }
        self.end_round_message(
            hooks,
            eng,
            ids,
            players,
            "#VIP_Assassinated",
            Some(Team::Terrorist),
        );
        self.terminate_round(eng.time(), delay, WinStatus::Terrorists);
    }
    /// The sentence in the centre of every screen, then its log line: `team` is the team the
    /// round-end event names (GetTeam of the winner), None for a draw or the game commencing,
    /// which log as "World triggered". The scores are the ones the caller has already counted.
    pub(super) fn end_round_message(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        sentence: &str,
        team: Option<Team>,
    ) {
        hud::text_msg_all(eng, ids, HUD_PRINTCENTER, sentence, &[]);
        if let Some(winner) = team {
            crate::bots::celebrate_wins(
                hooks,
                &mut self.unsaid,
                eng,
                players,
                winner,
                self.bot_round_start,
            );
        }
        let message = sentence.strip_prefix('#').unwrap_or(sentence);
        self.news.push(team.map_or(RoundNews::Draw, RoundNews::Won));
        let (ct, t) = (self.ct_wins, self.t_wins);
        let line = match team {
            Some(team) => {
                let team = match team {
                    Team::CounterTerrorist => "CT",
                    Team::Terrorist => "TERRORIST",
                };
                format!("Team \"{team}\" triggered \"{message}\" (CT \"{ct}\") (T \"{t}\")\n")
            }
            None => format!("World triggered \"{message}\" (CT \"{ct}\") (T \"{t}\")\n"),
        };
        util_log_printf(eng, line);
        util_log_printf(eng, "World triggered \"Round_End\"\n");
        // the game additions: FireTargets("game_round_end"), run by the game once the call is done.
        self.fire_round_end = true;
    }

    /// The CTs win the round and get its money.
    /// The score counts only once the game has started (needed_players).
    fn round_cts(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        delay: f32,
    ) {
        broadcast(eng, ids, "ctwin");
        self.account_ct += if self.map.bomb_target {
            REWARD_BOMB_DEFUSED
        } else {
            REWARD_CTS_WIN
        };
        if !self.needed_players {
            self.ct_wins += 1;
            self.update_team_scores(eng, ids);
        }
        self.end_round_message(
            hooks,
            eng,
            ids,
            players,
            "#CTs_Win",
            Some(Team::CounterTerrorist),
        );
        self.terminate_round(eng.time(), delay, WinStatus::Cts);
    }

    /// The Terrorists win the round and get its
    /// money. The score counts as in Round_Cts.
    fn round_ts(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        delay: f32,
    ) {
        broadcast(eng, ids, "terwin");
        self.account_t += if self.map.bomb_target {
            REWARD_BOMB_EXPLODED
        } else {
            REWARD_TERRORISTS_WIN
        };
        if !self.needed_players {
            self.t_wins += 1;
            self.update_team_scores(eng, ids);
        }
        self.end_round_message(
            hooks,
            eng,
            ids,
            players,
            "#Terrorists_Win",
            Some(Team::Terrorist),
        );
        self.terminate_round(eng.time(), delay, WinStatus::Terrorists);
    }

    /// The time is over on a map without a goal, with mp_roundover 1.
    fn round_over(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        delay: f32,
    ) {
        self.end_round_message(hooks, eng, ids, players, "#Cstrike_Tutor_Round_Over", None);
        broadcast(eng, ids, "rounddraw");
        self.terminate_round(eng.time(), delay, WinStatus::Draw);
    }

    /// Nobody wins and no money is paid.
    fn round_draw(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        delay: f32,
    ) {
        self.end_round_message(hooks, eng, ids, players, "#Round_Draw", None);
        broadcast(eng, ids, "rounddraw");
        self.terminate_round(eng.time(), delay, WinStatus::Draw);
    }

    /// The CT wins, then the T wins.
    pub(super) fn update_team_scores(&self, eng: &mut dyn EngineApi, ids: &Ids) {
        hud::team_score(eng, ids, MsgDest::All, "CT", self.ct_wins);
        hud::team_score(eng, ids, MsgDest::All, "TERRORIST", self.t_wins);
    }

    /// The CT team gets the bomb money, and
    /// the living Terrorists get none for the next round.
    fn target_saved(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        delay: f32,
    ) {
        broadcast(eng, ids, "ctwin");
        self.account_ct += REWARD_TARGET_BOMB_SAVED;
        if !self.needed_players {
            self.ct_wins += 1;
            self.update_team_scores(eng, ids);
        }
        self.end_round_message(
            hooks,
            eng,
            ids,
            players,
            "#Target_Saved",
            Some(Team::CounterTerrorist),
        );
        self.terminate_round(eng.time(), delay, WinStatus::Cts);
        mark_living_players(players, eng, Team::Terrorist);
    }

    /// Target_Bombed: the Terrorists win the round for the explosion and get the bomb money.
    fn target_bombed(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        delay: f32,
    ) {
        broadcast(eng, ids, "terwin");
        self.account_t += REWARD_TARGET_BOMB;
        if !self.needed_players {
            self.t_wins += 1;
            self.update_team_scores(eng, ids);
        }
        self.end_round_message(
            hooks,
            eng,
            ids,
            players,
            "#Target_Bombed",
            Some(Team::Terrorist),
        );
        self.terminate_round(eng.time(), delay, WinStatus::Terrorists);
    }

    /// Target_Defused: the CTs win the round for the defuse and get the defuse money, and the
    /// Terrorists the planted money.
    fn target_defused(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        delay: f32,
    ) {
        broadcast(eng, ids, "ctwin");
        // the game additions: the old sound comes after "ctwin"; with the cvar at 0 the bomb sent
        // it at the defuse already.
        if eng.cvar_get_float(CvarRef::Handle(self.cvars.old_bomb_defused_sound)) != 0.0 {
            broadcast(eng, ids, "BOMBDEF");
        }
        self.account_ct += REWARD_BOMB_DEFUSED;
        self.account_t += REWARD_BOMB_PLANTED;
        if !self.needed_players {
            self.ct_wins += 1;
            self.update_team_scores(eng, ids);
        }
        self.end_round_message(
            hooks,
            eng,
            ids,
            players,
            "#Bomb_Defused",
            Some(Team::CounterTerrorist),
        );
        self.terminate_round(eng.time(), delay, WinStatus::Cts);
    }

    /// The Terrorists get the money,
    /// and the living CTs get none for the next round.
    fn hostage_not_rescued(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        delay: f32,
    ) {
        broadcast(eng, ids, "terwin");
        self.account_t += REWARD_HOSTAGE_NOT_RESCUED;
        if !self.needed_players {
            self.t_wins += 1;
            self.update_team_scores(eng, ids);
        }
        self.end_round_message(
            hooks,
            eng,
            ids,
            players,
            "#Hostages_Not_Rescued",
            Some(Team::Terrorist),
        );
        self.terminate_round(eng.time(), delay, WinStatus::Terrorists);
        mark_living_players(players, eng, Team::CounterTerrorist);
    }

    /// No money is paid for it.
    fn prison_not_escaped(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        delay: f32,
    ) {
        broadcast(eng, ids, "ctwin");
        if !self.needed_players {
            self.ct_wins += 1;
            self.update_team_scores(eng, ids);
        }
        self.end_round_message(
            hooks,
            eng,
            ids,
            players,
            "#Terrorists_Not_Escaped",
            Some(Team::CounterTerrorist),
        );
        self.terminate_round(eng.time(), delay, WinStatus::Cts);
    }

    /// Every hostage is rescued, the CTs win
    /// and get RR_ALL_HOSTAGES_RESCUED. Its `return false` is why the round-end check that calls
    /// it does not end the win check.
    fn hostage_rescue(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        delay: f32,
    ) {
        broadcast(eng, ids, "ctwin");
        self.account_ct += RR_ALL_HOSTAGES_RESCUED;
        if !self.needed_players {
            self.ct_wins += 1;
            self.update_team_scores(eng, ids);
        }
        self.end_round_message(
            hooks,
            eng,
            ids,
            players,
            "#All_Hostages_Rescued",
            Some(Team::CounterTerrorist),
        );
        self.terminate_round(eng.time(), delay, WinStatus::Cts);
        self.news.push(RoundNews::HostagesRescued);
    }

    /// The CTs win once they rescued mp_hostages_rescued_ratio of the hostages. Returns true
    /// only when the round ended.
    pub(super) fn hostage_rescue_round_end_check(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        hooks: &CombatHooks,
    ) -> bool {
        let mut count = 0;
        let mut from = None;
        while let Some(ent) = eng.find_entity_by_string(from, EntField::ClassName, "hostage_entity")
        {
            count += 1;
            from = Some(ent);
            // The reference asks each hostage and, with its additions, leaves the answer unused.
            let alive = eng
                .ent(ent)
                .is_some_and(|v| v.deadflag != crate::consts::DEAD_DEAD);
            crate::questions::is_alive(hooks, eng, ent, alive);
        }
        // the game additions: the CTs win once they rescued mp_hostages_rescued_ratio of the
        // hostages, at most all, whether any is still alive or not. The product stays in the x87
        // register (CHalfLifeMultiplay::HostageRescueRoundEndCheck in the original game cs.so).
        let ratio = eng
            .cvar_get_float(CvarRef::Handle(self.cvars.hostages_rescued_ratio))
            .min(1.0);
        if count > 0 && f64::from(self.hostages_rescued) >= f64::from(count) * f64::from(ratio) {
            return self.round_end(
                eng,
                ids,
                players,
                hooks,
                WinStatus::Cts,
                event::ALL_HOSTAGES_RESCUED,
            );
        }
        false
    }

    /// The Terrorists get the VIP money.
    fn vip_not_escaped(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        delay: f32,
    ) {
        broadcast(eng, ids, "terwin");
        self.account_t += REWARD_VIP_NOT_ESCAPED;
        if !self.needed_players {
            self.t_wins += 1;
            self.update_team_scores(eng, ids);
        }
        self.end_round_message(
            hooks,
            eng,
            ids,
            players,
            "#VIP_Not_Escaped",
            Some(Team::Terrorist),
        );
        self.terminate_round(eng.time(), delay, WinStatus::Terrorists);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One of five escaped, and the float 0.2 is a little over a fifth, so the CTs get a little
    /// less than 2800. A NaN ratio is INT_MIN.
    #[test]
    fn the_escape_reward_is_cut_before_it_is_rounded() {
        assert_eq!(escape_reward(0, 0.2, REWARD_CTS_PREVENT_ESCAPE), 2799);
        assert_eq!(
            escape_reward(1400, 0.2, REWARD_ESCAPING_TERRORISTS_NEUTRALIZED),
            3999
        );
        assert_eq!(escape_reward(0, f32::NAN, 3500), i32::MIN);
    }
}
