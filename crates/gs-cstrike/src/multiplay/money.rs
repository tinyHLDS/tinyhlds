//! The round money of CHalfLifeMultiplay: the loser bonus, the team accounts, and the players who
//! get no money at the next round.

use std::collections::BTreeMap;

use gs_hooks::surface::EngineApi;

use super::{Rules, WinStatus};
use crate::hostage::RR_RESCUED_HOSTAGE;
use crate::player::{is_dead, Player, Team};

/// `REWARD_LOSER_BONUS_DEFAULT`: the loser bonus of a new match.
pub(super) const LOSER_BONUS_DEFAULT: i32 = 1400;
/// `REWARD_LOSER_BONUS_MIN`: the bonus after a win that ends a streak.
const LOSER_BONUS_MIN: i32 = 1500;
/// `REWARD_LOSER_BONUS_MAX`: the bonus stops growing here.
const LOSER_BONUS_MAX: i32 = 3000;
/// `REWARD_LOSER_BONUS_ADD`: the growth of a streak.
const LOSER_BONUS_ADD: i32 = 500;

impl Rules {
    /// The loser bonus of the round that just ended, and the team accounts it pays into. The loser
    /// of a streak gets a bonus that grows by 500 each round until it is 3000; the win that ends a
    /// T streak resets it to 1500. `hostage_money` is the acct_tmp of the round end (see `hostage::round_end_money`), paid to the winner. The rescued hostages' money is added
    /// last.
    pub(super) fn round_bonus(&mut self, hostage_money: i32) {
        match self.win_status {
            WinStatus::Terrorists => {
                if self.consec_t_loses > 1 {
                    self.loser_bonus = LOSER_BONUS_MIN;
                }
                self.consec_t_loses = 0;
                self.consec_ct_loses += 1;
            }
            WinStatus::Cts => {
                if self.consec_ct_loses > 1 {
                    self.loser_bonus = LOSER_BONUS_MIN;
                }
                self.consec_ct_loses = 0;
                self.consec_t_loses += 1;
            }
            WinStatus::None | WinStatus::Draw => {}
        }
        // The growth tests the cap before it adds: a streak of either side
        // grows the bonus while it is below LOSER_BONUS_MAX.
        if self.loser_bonus < LOSER_BONUS_MAX
            && (self.consec_t_loses > 1 || self.consec_ct_loses > 1)
        {
            self.loser_bonus += LOSER_BONUS_ADD;
        }
        match self.win_status {
            WinStatus::Terrorists => {
                self.account_t += hostage_money;
                self.account_ct += self.loser_bonus;
            }
            WinStatus::Cts => {
                self.account_ct += hostage_money;
                // The Terrorists get the bonus only on a map without an escape zone
                //.
                if !self.map.escape_zone {
                    self.account_t += self.loser_bonus;
                }
            }
            WinStatus::None | WinStatus::Draw => {}
        }
        // The CTs get RR_RESCUED_HOSTAGE for each hostage rescued.
        self.account_ct += self.hostages_rescued * RR_RESCUED_HOSTAGE;
    }
}

/// The living players of `team` get no money at the start of the next round.
pub(super) fn mark_living_players(
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    team: Team,
) {
    for (&ent, player) in players.iter_mut() {
        let health = eng.ent(ent).map_or(0.0, |v| v.health);
        if player.team == Some(team) && health > 0.0 && !is_dead(eng, ent) {
            player.receives_no_money_next_round = true;
        }
    }
}
