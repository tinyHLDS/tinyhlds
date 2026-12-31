//! The team limits of CHalfLifeMultiplay that the team menu checks: TeamFull, TeamStacked and
//! SelectDefaultTeam.

use gs_hooks::surface::{CvarRef, EngineApi};
use gs_hooks::CombatHooks;
use gs_proto::text::Text as _;

use super::{Rules, WinStatus};
use crate::player::Team;
use crate::spawnpoints::SpawnPoint;
use crate::weapons::base::since;

/// `m_iSpawnPointCount_Terrorist` and `m_iSpawnPointCount_CT`: the info_player_deathmatch and
/// info_player_start spots of the map. The spawn list holds exactly those entities, so counting it
/// is UTIL_CountEntities by those classnames.
fn spawn_count(spawns: &[SpawnPoint], team: Team) -> i32 {
    let deathmatch = team == Team::Terrorist;
    spawns.iter().filter(|s| s.deathmatch == deathmatch).count() as i32
}

/// `SCENARIO_BLOCK_*`: the round ends that the letters of `mp_round_infinite` stop.
pub(crate) mod scenario {
    pub(crate) const TIME_EXPIRED: i32 = 1 << 0;
    pub(crate) const NEED_PLAYERS: i32 = 1 << 1;
    pub(crate) const VIP_ESCAPE: i32 = 1 << 2;
    pub(crate) const PRISON_ESCAPE: i32 = 1 << 3;
    pub(crate) const BOMB: i32 = 1 << 4;
    pub(crate) const TEAM_EXTERMINATION: i32 = 1 << 5;
    pub(crate) const HOSTAGE_RESCUE: i32 = 1 << 6;
    pub(crate) const VIP_ESCAPE_TIME: i32 = 1 << 7;
    pub(crate) const PRISON_ESCAPE_TIME: i32 = 1 << 8;
    pub(crate) const BOMB_TIME: i32 = 1 << 9;
    pub(crate) const HOSTAGE_RESCUE_TIME: i32 = 1 << 10;
}

/// `DEFUSERALLOCATION_*`: what `mp_defuser_allocation` gives the Counter-Terrorists of a bomb map.
pub(crate) const DEFUSERALLOCATION_RANDOM: i32 = 1;
pub(crate) const DEFUSERALLOCATION_ALL: i32 = 2;

impl Rules {
    /// The round ends that the letters of `mp_round_infinite` stop, as `scenario` bits.
    pub(super) fn blocked_scenarios(&self, eng: &dyn EngineApi) -> i32 {
        read_flags(eng.cvar_get_string(CvarRef::Handle(self.cvars.round_infinite)))
    }

    /// Whether two random Counter-Terrorists get the defuse kits of the round.
    pub(crate) fn has_random_defusers(&self, eng: &dyn EngineApi) -> bool {
        self.map.bomb_target
            && eng.cvar_get_float(CvarRef::Handle(self.cvars.defuser_allocation)) as i32
                == DEFUSERALLOCATION_RANDOM
    }

    /// The allow_spectators cvar (AllowSpec) as a flag.
    pub(crate) fn allow_spectators(&self, eng: &dyn EngineApi) -> bool {
        eng.cvar_get_float(CvarRef::Handle(self.cvars.allow_spectators)) != 0.0
    }

    /// IsRoundInfinite with no flag: `mp_round_infinite` is on.
    pub(crate) fn is_round_infinite(&self, eng: &dyn EngineApi) -> bool {
        eng.cvar_get_float(CvarRef::Handle(self.cvars.round_infinite)) > 0.0
    }

    /// Whether `mp_round_infinite` is "1", or names one of the `flags` with its letters.
    pub(crate) fn has_round_infinite(&self, eng: &dyn EngineApi, flags: i32) -> bool {
        let text = eng.cvar_get_string(CvarRef::Handle(self.cvars.round_infinite));
        if text.raw().first() == Some(&b'1') {
            return true;
        }
        flags != 0 && read_flags(text) & flags != 0
    }

    /// `m_bGameStarted`: both teams have had players.
    pub(crate) fn is_game_started(&self) -> bool {
        self.game_started
    }

    /// The round is won or drawn, and the next one is due.
    pub(crate) fn is_round_over(&self) -> bool {
        self.win_status != WinStatus::None
    }

    /// Whether a player who joins now still spawns in this round (`mp_roundrespawn_time`).
    pub(crate) fn may_join_late(&self, eng: &dyn EngineApi) -> bool {
        let time = eng.cvar_get_float(CvarRef::Handle(self.cvars.roundrespawn_time));
        time == -1.0 || since(eng.time(), self.round_start_time) < f64::from(time)
    }

    /// `mp_autoteambalance` is on.
    pub(crate) fn balances_teams(&self, eng: &dyn EngineApi) -> bool {
        eng.cvar_get_float(CvarRef::Handle(self.cvars.autoteambalance)) > 0.0
    }

    /// team_full under its chain.
    pub(crate) fn team_full(
        &self,
        eng: &mut dyn EngineApi,
        team: Option<Team>,
        spawns: &[SpawnPoint],
        hooks: &CombatHooks,
    ) -> bool {
        let team = team.map_or(0, team_id);
        hooks.team_full.dispatch(&mut (), eng, team, |_, _, team| {
            self.team_full_port(team_of(team), spawns)
        })
    }

    /// TeamFull: a team is full when its players reach its spawn count. No team (UNASSIGNED) is
    /// never full. GoToIntermission sets the counts to 0 and no Think counts again, so in the
    /// intermission both teams are full.
    fn team_full_port(&self, team: Option<Team>, spawns: &[SpawnPoint]) -> bool {
        match team {
            Some(_) if self.is_game_over() => true,
            Some(Team::Terrorist) => self.num_t >= spawn_count(spawns, Team::Terrorist),
            Some(Team::CounterTerrorist) => {
                self.num_ct >= spawn_count(spawns, Team::CounterTerrorist)
            }
            None => false,
        }
    }

    /// team_stacked under its chain.
    pub(crate) fn team_stacked(
        &self,
        eng: &mut dyn EngineApi,
        new: Option<Team>,
        cur: u8,
        hooks: &CombatHooks,
    ) -> bool {
        let new = new.map_or(0, team_id);
        hooks
            .team_stacked
            .dispatch(&mut (), eng, new, i32::from(cur), |_, _, new, cur| {
                self.team_stacked_port(team_of(new), team_of(cur))
            })
    }

    /// TeamStacked: a join is refused when the new team would outnumber the other by more than
    /// mp_limitteams. A player may stay on its own team. The current team is None for both
    /// UNASSIGNED and SPECTATOR, which the original's two branches treat alike.
    fn team_stacked_port(&self, new: Option<Team>, cur: Option<Team>) -> bool {
        if new == cur || self.limit_teams == 0 {
            return false;
        }
        let limit = self.limit_teams;
        // A player already on a team has one of its own counted, so the limit is one less.
        let slack = if cur.is_some() { limit - 1 } else { limit };
        match new {
            Some(Team::Terrorist) => self.num_t + 1 > self.num_ct + slack,
            Some(Team::CounterTerrorist) => self.num_ct + 1 > self.num_t + slack,
            None => false,
        }
    }

    /// The smaller team, else the team that
    /// lost the last round, else a coin toss. The team is then the other one if it is full, and
    /// None (UNASSIGNED) if both are.
    pub(crate) fn select_default_team(
        &self,
        eng: &mut dyn EngineApi,
        spawns: &[SpawnPoint],
        hooks: &CombatHooks,
    ) -> Option<Team> {
        let team = if self.num_t < self.num_ct {
            Team::Terrorist
        } else if self.num_t > self.num_ct {
            Team::CounterTerrorist
        } else if self.consec_t_loses > 0 {
            Team::Terrorist
        } else if self.consec_ct_loses > 0 || eng.random_long(0, 1) == 0 {
            Team::CounterTerrorist
        } else {
            Team::Terrorist
        };
        if !self.team_full(eng, Some(team), spawns, hooks) {
            return Some(team);
        }
        let other = match team {
            Team::Terrorist => Team::CounterTerrorist,
            Team::CounterTerrorist => Team::Terrorist,
        };
        if self.team_full(eng, Some(other), spawns, hooks) {
            None
        } else {
            Some(other)
        }
    }
}

/// The flags of the letters `a` to `z` in a text: `a` is 1, `b` is 2 and so on.
pub(crate) fn read_flags(text: &str) -> i32 {
    text.bytes()
        .filter(u8::is_ascii_lowercase)
        .fold(0, |flags, c| flags | 1 << (c - b'a'))
}

/// TeamName of a team: TERRORIST is 1 and CT 2.
fn team_id(team: Team) -> i32 {
    match team {
        Team::Terrorist => 1,
        Team::CounterTerrorist => 2,
    }
}

/// The team of a TeamName. None for UNASSIGNED, SPECTATOR and any other number.
fn team_of(id: i32) -> Option<Team> {
    match id {
        1 => Some(Team::Terrorist),
        2 => Some(Team::CounterTerrorist),
        _ => None,
    }
}
