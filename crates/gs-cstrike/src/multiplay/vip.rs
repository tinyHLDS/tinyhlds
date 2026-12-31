//! The VIP of an assassination map: m_pVIP, the VIP queue and the pick of the next VIP, with
//! CBasePlayer::MakeVIP. The rules own the VIP state; the players only carry m_bIsVIP and
//! m_bEscaped.

use std::collections::BTreeMap;

use gs_hooks::surface::{EngineApi, MsgDest};

use super::{win, Rules};
use crate::player::death::set_client_user_info_model;
use crate::player::hud::{text_msg_body, HUD_PRINTCENTER};
use crate::player::{Ids, ModelName, Msg, Player, Team};

/// `MAX_VIP_QUEUES`.
pub(super) const MAX_VIP_QUEUES: usize = 5;

/// `CS_NUM_SKIN`, the numSkins of ResetCurrentVIP.
const CS_NUM_SKIN: i32 = 4;

/// `m_iTeam == CT`, the test of the queue and the pick.
fn is_ct(players: &BTreeMap<u16, Player>, ent: u16) -> bool {
    players
        .get(&ent)
        .is_some_and(|p| p.team == Some(Team::CounterTerrorist))
}

/// A center print with one argument, as ClientPrint(pev, HUD_PRINTCENTER, msg, arg) sends it.
fn center_print(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, msg: &str, params: &[&str]) {
    let body = text_msg_body(HUD_PRINTCENTER, msg, params);
    eng.message(MsgDest::One(ent), ids.get(Msg::TextMsg), &body);
}

impl Rules {
    /// `m_pVIP != nullptr`.
    pub(crate) fn has_vip(&self) -> bool {
        self.vip.is_some()
    }

    /// `m_iConsecutiveVIP = 10`, the line of CBasePlayer::Kill for the VIP.
    pub(crate) fn vip_killed_self(&mut self, ent: u16) {
        if self.vip == Some(ent) {
            self.consecutive_vip = 10;
        }
    }

    /// `if (pPlayer->m_bIsVIP) m_pVIP = nullptr`, ClientDisconnected.
    pub(crate) fn vip_disconnected(&mut self, is_vip: bool) {
        if is_vip {
            self.vip = None;
        }
    }

    /// make_vip: the function below, under its chain.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn make_vip(
        &mut self,
        eng: &mut dyn EngineApi,
        players: &mut BTreeMap<u16, Player>,
        ent: u16,
        hooks: &gs_hooks::CombatHooks,
    ) {
        hooks
            .make_vip
            .dispatch(&mut (), eng, ent, |_, eng, a_player| {
                self.make_vip_port(eng, players, a_player, hooks)
            })
    }

    fn make_vip_port(
        &mut self,
        eng: &mut dyn EngineApi,
        players: &mut BTreeMap<u16, Player>,
        ent: u16,
        hooks: &gs_hooks::CombatHooks,
    ) {
        let Some(player) = players.get_mut(&ent) else {
            return;
        };
        if let Some(v) = eng.ent_mut(ent) {
            v.body = 0;
        }
        player.model = ModelName::Vip;
        let current = eng.info_key_value(ent, "model");
        set_client_user_info_model(eng, ent, &current, Some("vip"), hooks);
        crate::log_triggered(eng, ent, &player.netname, "CT", "Became_VIP");
        player.team = Some(Team::CounterTerrorist);
        player.is_vip = true;
        player.not_killed = false;
        self.vip = Some(ent);
        self.consecutive_vip = 1;
    }

    /// Not a full compaction: a lone entry in the last slot only moves up to the second.
    fn stack_vip_queue(&mut self) {
        let q = &mut self.vip_queue;
        for i in (1..=MAX_VIP_QUEUES - 2).rev() {
            if q[i - 1].is_some() {
                if q[i].is_none() {
                    q[i] = q[i + 1];
                    q[i + 1] = None;
                }
            } else {
                q[i - 1] = q[i];
                q[i] = q[i + 1];
                q[i + 1] = None;
            }
        }
    }

    /// The loop of IsVIPQueueEmpty and AddToVIPQueue that drops the players who are no longer CTs,
    /// then StackVIPQueue.
    fn drop_non_cts(&mut self, players: &BTreeMap<u16, Player>) {
        for slot in &mut self.vip_queue {
            if slot.is_some_and(|e| !is_ct(players, e)) {
                *slot = None;
            }
        }
        self.stack_vip_queue();
    }

    pub(crate) fn is_vip_queue_empty(&mut self, players: &BTreeMap<u16, Player>) -> bool {
        self.drop_non_cts(players);
        self.vip_queue.iter().all(Option::is_none)
    }

    pub(crate) fn add_to_vip_queue(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        ent: u16,
    ) -> bool {
        self.drop_non_cts(players);
        if !is_ct(players, ent) {
            return false;
        }
        if let Some(j) = self.vip_queue.iter().position(|&s| s == Some(ent)) {
            let pos = (j + 1).to_string();
            center_print(eng, ids, ent, "#Game_in_position", &[&pos]);
            return false;
        }
        if let Some(j) = self.vip_queue.iter().position(Option::is_none) {
            self.vip_queue[j] = Some(ent);
            self.stack_vip_queue();
            let pos = (j + 1).to_string();
            center_print(eng, ids, ent, "#Game_added_position", &[&pos]);
            return true;
        }
        center_print(eng, ids, ent, "#All_VIP_Slots_Full", &[]);
        false
    }

    /// m_pVIP itself is left as it is: every caller makes a new VIP right after.
    fn reset_current_vip(
        &mut self,
        eng: &mut dyn EngineApi,
        players: &mut BTreeMap<u16, Player>,
        hooks: &gs_hooks::CombatHooks,
    ) {
        let Some(ent) = self.vip else {
            return;
        };
        let (model, name) = match eng.random_long(0, CS_NUM_SKIN) {
            1 => (ModelName::Gsg9, "gsg9"),
            2 => (ModelName::Sas, "sas"),
            3 => (ModelName::Gign, "gign"),
            _ => (ModelName::Urban, "urban"),
        };
        let current = eng.info_key_value(ent, "model");
        set_client_user_info_model(eng, ent, &current, Some(name), hooks);
        if let Some(player) = players.get_mut(&ent) {
            player.model = model;
            player.is_vip = false;
            player.not_killed = false;
        }
    }

    /// The queue's head first; else, after three rounds of one VIP, the next CT in turn
    /// (m_iLastPick wraps at m_iNumCT, the count RestartRound took); else, with no VIP, the
    /// first CT. The players are walked in entity order, the dormant ones skipped.
    pub(super) fn pick_next_vip(
        &mut self,
        eng: &mut dyn EngineApi,
        players: &mut BTreeMap<u16, Player>,
        hooks: &gs_hooks::CombatHooks,
    ) {
        if !self.is_vip_queue_empty(players) {
            if self.vip.is_some() {
                self.reset_current_vip(eng, players, hooks);
            }
            if let Some(i) = self.vip_queue.iter().position(Option::is_some) {
                let next = self.vip_queue[i].unwrap_or_default();
                self.vip = Some(next);
                self.make_vip(eng, players, next, hooks);
                self.vip_queue[i] = None;
                self.stack_vip_queue();
                self.consecutive_vip = 0;
            }
        } else if self.consecutive_vip >= 3 {
            self.last_vip_pick += 1;
            if self.last_vip_pick > self.num_ct {
                self.last_vip_pick = 1;
            }
            let mut count = 1;
            let mut last_player = None;
            let mut pick = None;
            for (&ent, player) in players.iter() {
                if win::is_dormant(eng, ent) {
                    continue;
                }
                let ct = player.team == Some(Team::CounterTerrorist);
                if ct && count == self.last_vip_pick {
                    // The current VIP gives the turn to the player before it, whatever its team.
                    pick = match last_player {
                        Some(last) if Some(ent) == self.vip => Some(last),
                        _ => Some(ent),
                    };
                    break;
                }
                if ct {
                    count += 1;
                }
                if player.team_index() != 3 {
                    last_player = Some(ent);
                }
            }
            if let Some(pick) = pick {
                if self.vip.is_some() {
                    self.reset_current_vip(eng, players, hooks);
                }
                self.make_vip(eng, players, pick, hooks);
                self.consecutive_vip = 0;
            }
        } else if self.vip.is_none() {
            let first = players
                .iter()
                .find(|&(&ent, p)| {
                    !win::is_dormant(eng, ent) && p.team == Some(Team::CounterTerrorist)
                })
                .map(|(&ent, _)| ent);
            if let Some(ent) = first {
                self.make_vip(eng, players, ent, hooks);
                self.consecutive_vip = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;

    /// StackVIPQueue moves a lone last entry only to the second slot, so a new entry takes the
    /// first slot, ahead of it.
    #[test]
    fn a_new_entry_goes_ahead_of_a_lone_last_one() {
        let mut eng = Double::new(4);
        let ids = crate::player::usermsg::link(&mut eng);
        let mut players = BTreeMap::new();
        for ent in [1, 2] {
            let player = Player {
                team: Some(Team::CounterTerrorist),
                ..Player::default()
            };
            players.insert(ent, player);
        }
        let mut rules = Rules {
            vip_queue: [None, None, None, None, Some(2)],
            ..Rules::default()
        };
        assert!(rules.add_to_vip_queue(&mut eng, &ids, &players, 1));
        let body = text_msg_body(HUD_PRINTCENTER, "#Game_added_position", &["1"]);
        assert!(eng
            .sent
            .contains(&(MsgDest::One(1), ids.get(Msg::TextMsg), body)));
        rules.pick_next_vip(&mut eng, &mut players, &Default::default());
        assert!(players[&1].is_vip);
        assert!(!players[&2].is_vip);
    }

    /// After three rounds of the first VIP, the second CT is the next one: m_iLastPick starts at 1
    /// and is incremented before the pick.
    #[test]
    fn the_second_ct_follows_the_first_vip() {
        let mut eng = Double::new(4);
        let mut players = BTreeMap::new();
        for ent in [1, 2] {
            let player = Player {
                team: Some(Team::CounterTerrorist),
                ..Player::default()
            };
            players.insert(ent, player);
        }
        let mut rules = Rules {
            num_ct: 2,
            ..Rules::default()
        };
        rules.pick_next_vip(&mut eng, &mut players, &Default::default());
        assert!(players[&1].is_vip);
        rules.consecutive_vip = 3;
        rules.pick_next_vip(&mut eng, &mut players, &Default::default());
        assert!(players[&2].is_vip);
        assert!(!players[&1].is_vip);
    }
}
