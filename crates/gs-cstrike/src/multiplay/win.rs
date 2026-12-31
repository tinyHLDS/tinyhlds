//! The win conditions of CHalfLifeMultiplay: CheckWinConditions with its player counts,
//! NeededPlayersCheck and TeamExterminationCheck, the round ends they call, and the respawn check
//! of a joining player.

use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};
use gs_hooks::CombatHooks;

use super::end::event;
use super::team::scenario;
use super::{Rules, WinStatus};
use crate::actors::Actors;
use crate::entity::GameState;
use crate::fire::fire_targets;
use crate::kind::{Kind, UseType};
use crate::player::hud::{self, FADE_TO_BLACK, HUD_PRINTCONSOLE};
use crate::player::{is_dead, Ids, Menu, Msg, Player, Team};
use crate::{util_log_printf, FL_DORMANT};

/// The delay NeededPlayersCheck gives the first round.
const GAME_COMMENCE_DELAY: f32 = 3.0;
/// The living and dead players of each team, as InitializePlayerCounts counts them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) alive_ct: i32,
    dead_ct: i32,
    pub(crate) alive_t: i32,
    dead_t: i32,
}

/// CountTeamPlayers: the players of `team`, dormant ones left out.
pub(super) fn count_team_players(
    eng: &dyn EngineApi,
    players: &BTreeMap<u16, Player>,
    team: Team,
) -> i32 {
    let mut count = 0;
    for (&ent, player) in players {
        if player.team == Some(team) && !is_dormant(eng, ent) {
            count += 1;
        }
    }
    count
}

pub(crate) fn is_dormant(eng: &dyn EngineApi, ent: u16) -> bool {
    eng.ent(ent).is_some_and(|v| v.flags & FL_DORMANT != 0)
}

/// Training never ends a multiplayer round. A defused or exploded custom C4 instead fires its map
/// target once, and a rescued hostage fires the first rescue-area target which does *not* intersect
/// it. That last condition looks backward, but is the loop in the original literally.
pub(crate) fn check_training_win_conditions(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
) {
    if actors.rules.is_multiplayer() {
        return;
    }

    let c4_target = |noise1: bool, require_target: bool, state: &GameState, eng: &dyn EngineApi| {
        state.grenades.iter().find_map(|(&bomb_ent, grenade)| {
            let c4 = grenade.c4.as_ref()?;
            if !c4.just_blew {
                return None;
            }
            let bomb = eng.ent(bomb_ent)?;
            let target = if noise1 {
                bomb.noise1.clone()
            } else {
                bomb.target.clone()
            };
            (!require_target || !target.is_empty()).then_some((bomb.owner, target, bomb_ent))
        })
    };
    if actors.rules.bomb_defused {
        if let Some((owner, target, bomb)) = c4_target(false, false, state, eng) {
            if let Some(c4) = state.grenades.get_mut(&bomb).and_then(|g| g.c4.as_mut()) {
                c4.just_blew = false;
            }
            actors.rules.bomb_defused = false;
            fire_targets(state, actors, eng, &target, owner, owner, UseType::Toggle);
        }
    } else if actors.rules.target_bombed {
        if let Some((owner, target, bomb)) = c4_target(true, true, state, eng) {
            if let Some(c4) = state.grenades.get_mut(&bomb).and_then(|g| g.c4.as_mut()) {
                c4.just_blew = false;
            }
            actors.rules.target_bombed = false;
            fire_targets(state, actors, eng, &target, owner, owner, UseType::Toggle);
        }
    }

    let hostages: Vec<u16> = state.hostages.keys().copied().collect();
    for hostage in hostages {
        let Some(v) = eng.ent(hostage) else {
            continue;
        };
        if i32::from(v.deadflag) != crate::player::DEAD_RESPAWNABLE || !v.noise1.is_empty() {
            continue;
        }
        // UTIL_SetSize before CBaseEntity::Intersects.
        eng.set_size(hostage, [-16.0, -16.0, 0.0], [16.0, 16.0, 72.0]);
        let Some((hostage_min, hostage_max)) = eng.ent(hostage).map(|v| (v.absmin, v.absmax))
        else {
            continue;
        };
        let rescue = state.kept().into_iter().find(|&area| {
            if state.kind(area) != Some(Kind::FuncHostageRescue) {
                return false;
            }
            let Some(v) = eng.ent(area) else {
                return false;
            };
            // `break` is on the first rescue area which does NOT touch the hostage.
            (0..3).any(|axis| {
                hostage_min[axis] > v.absmax[axis] || hostage_max[axis] < v.absmin[axis]
            })
        });
        let Some(rescue) = rescue else {
            continue;
        };
        let target = eng
            .ent(rescue)
            .map(|v| v.target.clone())
            .unwrap_or_default();
        if let Some(v) = eng.ent_mut(hostage) {
            v.noise1 = "1".to_string();
        }
        fire_targets(state, actors, eng, &target, None, None, UseType::Toggle);
    }
}

impl Rules {
    /// Once a winner is known, and with mp_round_infinite 1, only the counts are taken. The
    /// letters of mp_round_infinite leave out one check each.
    pub(crate) fn check_win_conditions(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        hooks: &CombatHooks,
    ) {
        // CHalfLifeTraining overrides this virtual completely.
        if !self.is_multiplayer() {
            return;
        }
        hooks.check_win_conditions.dispatch(&mut (), eng, |_, eng| {
            self.check_win_conditions_port(eng, ids, players, hooks)
        });
    }

    fn check_win_conditions_port(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        hooks: &CombatHooks,
    ) {
        let counts = self.initialize_player_counts(eng, players);
        if self.win_status != WinStatus::None || self.has_round_infinite(eng, 0) {
            return;
        }
        let blocked = self.blocked_scenarios(eng);
        let runs = |check| blocked & check == 0;
        self.needed_players = false;
        // The first check that ends the round is the last one.
        let _ = runs(scenario::NEED_PLAYERS) && self.needed_players_check(eng, ids, players, hooks)
            || runs(scenario::VIP_ESCAPE) && self.vip_round_end_check(eng, ids, players, hooks)
            || runs(scenario::PRISON_ESCAPE)
                && self.prison_round_end_check(eng, ids, players, hooks, counts)
            || runs(scenario::BOMB) && self.bomb_round_end_check(eng, ids, players, hooks)
            || runs(scenario::TEAM_EXTERMINATION)
                && self.team_extermination_check(eng, ids, players, hooks, counts)
            || runs(scenario::HOSTAGE_RESCUE)
                && self.hostage_rescue_round_end_check(eng, ids, players, hooks);
    }

    fn vip_round_end_check(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        hooks: &CombatHooks,
    ) -> bool {
        if !self.map.vip_zone {
            return false;
        }
        let Some(vip) = self.vip else {
            return false;
        };
        let Some(player) = players.get(&vip) else {
            return false;
        };
        if player.escaped {
            self.round_end(eng, ids, players, hooks, WinStatus::Cts, event::VIP_ESCAPED)
        } else if is_dead(eng, vip) {
            self.round_end(
                eng,
                ids,
                players,
                hooks,
                WinStatus::Terrorists,
                event::VIP_ASSASSINATED,
            )
        } else {
            false
        }
    }

    /// The CT and T players, the
    /// ones who can spawn (not in the appearance menu), and the living and dead of each team.
    pub(crate) fn initialize_player_counts(
        &mut self,
        eng: &dyn EngineApi,
        players: &BTreeMap<u16, Player>,
    ) -> Counts {
        let mut c = Counts::default();
        self.num_ct = 0;
        self.num_t = 0;
        self.num_spawnable_ct = 0;
        self.num_spawnable_t = 0;
        self.have_escaped = 0;
        for (&ent, player) in players {
            if is_dormant(eng, ent) {
                continue;
            }
            let Some(team) = player.team else {
                continue;
            };
            let spawnable = player.menu != Menu::ChooseAppearance;
            let dead = is_dead(eng, ent);
            let (num, num_spawnable, alive, dead_count) = match team {
                Team::CounterTerrorist => (
                    &mut self.num_ct,
                    &mut self.num_spawnable_ct,
                    &mut c.alive_ct,
                    &mut c.dead_ct,
                ),
                Team::Terrorist => (
                    &mut self.num_t,
                    &mut self.num_spawnable_t,
                    &mut c.alive_t,
                    &mut c.dead_t,
                ),
            };
            *num += 1;
            *num_spawnable += i32::from(spawnable);
            if dead {
                *dead_count += 1;
            } else {
                *alive += 1;
            }
            if team == Team::Terrorist && player.escaped {
                self.have_escaped += 1;
            }
        }
        c
    }

    /// The `real_t` quotient is stored in the float `m_flEscapeRatio` and compared with the
    /// float 0.5 `m_flRequiredEscapeRatio`. With no escaper it is NaN (0/0) and passes neither
    /// ratio test.
    fn prison_round_end_check(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        hooks: &CombatHooks,
        c: Counts,
    ) -> bool {
        if !self.map.escape_zone {
            return false;
        }
        let ratio = (f64::from(self.have_escaped) / f64::from(self.num_escapers)) as f32;
        if ratio >= 0.5 {
            self.round_end(
                eng,
                ids,
                players,
                hooks,
                WinStatus::Terrorists,
                event::TERRORISTS_ESCAPED,
            )
        } else if c.alive_t == 0 && ratio < 0.5 {
            self.round_end(
                eng,
                ids,
                players,
                hooks,
                WinStatus::Cts,
                event::CTS_PREVENT_ESCAPE,
            )
        } else if c.alive_t == 0 && c.dead_t != 0 && self.num_spawnable_ct > 0 {
            self.round_end(
                eng,
                ids,
                players,
                hooks,
                WinStatus::Cts,
                event::ESCAPING_TERRORISTS_NEUTRALIZED,
            )
        } else {
            false
        }
    }

    /// Without a spawnable player of
    /// either team the scoring waits ("#Game_scoring"). When both teams have one and the game
    /// has not started, the game starts with a 3 s round. Returns true when the round ended.
    fn needed_players_check(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        hooks: &CombatHooks,
    ) -> bool {
        if self.num_spawnable_t == 0 || self.num_spawnable_ct == 0 {
            hud::text_msg_all(eng, ids, HUD_PRINTCONSOLE, "#Game_scoring", &[]);
            self.needed_players = true;
            self.game_started = false;
        }
        if !self.game_started && self.num_spawnable_t != 0 && self.num_spawnable_ct != 0 {
            // OnRoundEnd(WINSTATUS_DRAW, ROUND_GAME_COMMENCE, 3) runs NeededPlayersCheck(3).
            return self.round_end_after(
                eng,
                ids,
                players,
                hooks,
                WinStatus::Draw,
                event::GAME_COMMENCE,
                GAME_COMMENCE_DELAY,
            );
        }
        false
    }

    /// The freeze is off, the
    /// next restart is a complete reset, and the round restarts in `delay` seconds as a draw.
    /// The round-end sound of ROUND_GAME_COMMENCE is not ported.
    pub(super) fn game_commence(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        delay: f32,
    ) -> bool {
        util_log_printf(eng, "World triggered \"Game_Commencing\"\n");
        self.freeze_period = false;
        self.complete_reset = true;
        self.end_round_message(hooks, eng, ids, players, "#Game_Commencing", None);
        let now = eng.time();
        self.terminate_round(now, delay, WinStatus::Draw);
        self.game_started = true;
        true
    }

    /// BombRoundEndCheck: a bomb target hit ends the round for the Terrorists, a defused bomb for
    /// the CTs. Returns true when the round ended.
    fn bomb_round_end_check(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        hooks: &CombatHooks,
    ) -> bool {
        if self.target_bombed && self.map.bomb_target {
            self.round_end(
                eng,
                ids,
                players,
                hooks,
                WinStatus::Terrorists,
                event::TARGET_BOMB,
            )
        } else if self.bomb_defused && self.map.bomb_target {
            self.round_end(
                eng,
                ids,
                players,
                hooks,
                WinStatus::Cts,
                event::BOMB_DEFUSED,
            )
        } else {
            false
        }
    }

    /// With both teams on the server and able to spawn, a team with no one alive, and a dead one,
    /// loses. The Counter-Terrorists do not win while a bomb ticks. With one team missing, a round
    /// with nobody alive is a draw. Returns true when the round ended, as the original
    /// OnRoundEnd_Intercept calls do.
    fn team_extermination_check(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &mut BTreeMap<u16, Player>,
        hooks: &CombatHooks,
        c: Counts,
    ) -> bool {
        if self.num_ct > 0
            && self.num_spawnable_ct > 0
            && self.num_t > 0
            && self.num_spawnable_t > 0
        {
            if c.alive_t == 0 && c.dead_t != 0 && c.alive_ct > 0 && !self.bomb_live {
                return self.round_end(eng, ids, players, hooks, WinStatus::Cts, event::CTS_WIN);
            }
            if c.alive_ct == 0 && c.dead_ct != 0 {
                return self.round_end(
                    eng,
                    ids,
                    players,
                    hooks,
                    WinStatus::Terrorists,
                    event::TERRORISTS_WIN,
                );
            }
            false
        } else if c.alive_ct == 0 && c.alive_t == 0 {
            self.round_end(eng, ids, players, hooks, WinStatus::Draw, event::END_DRAW)
        } else {
            false
        }
    }

    /// A player who has not spawned this round may spawn in its first mp_roundrespawn_time
    /// seconds (-1 is no limit), or when a team is missing. Otherwise the player waits, and with
    /// mp_fadetoblack 1 the screen goes black. mp_forcerespawn skips these rules. A player in the
    /// appearance menu does not spawn. The team counts it makes are kept for the round.
    pub(crate) fn fplayer_can_respawn(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        ent: u16,
        hooks: &CombatHooks,
    ) -> bool {
        // CHalfLifeTraining::FPlayerCanRespawn always returns TRUE.
        if !self.is_multiplayer() {
            return true;
        }
        hooks
            .fplayer_can_respawn
            .dispatch(&mut (), eng, ent, |_, eng, ent| {
                self.can_respawn_port(eng, ids, players, ent)
            })
    }

    fn can_respawn_port(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        ent: u16,
    ) -> bool {
        let Some(player) = players.get(&ent) else {
            return false;
        };
        let in_menu = player.menu == Menu::ChooseAppearance;
        if eng.cvar_get_float(CvarRef::Handle(self.cvars.forcerespawn)) > 0.0 {
            return !in_menu;
        }
        if player.num_spawns > 0 {
            return false;
        }
        self.num_ct = count_team_players(eng, players, Team::CounterTerrorist);
        self.num_t = count_team_players(eng, players, Team::Terrorist);
        let limit = eng.cvar_get_float(CvarRef::Handle(self.cvars.roundrespawn_time));
        let late = limit != -1.0
            && f64::from(eng.time()) > f64::from(self.round_start_time_real) + f64::from(limit);
        if self.num_t > 0 && self.num_ct > 0 && late {
            if eng.cvar_get_float(CvarRef::Handle(self.cvars.fadetoblack)) == 1.0 {
                eng.message(MsgDest::One(ent), ids.get(Msg::ScreenFade), &FADE_TO_BLACK);
            }
            return false;
        }
        !in_menu
    }
}
