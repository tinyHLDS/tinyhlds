//! The end of the game and the map change of CHalfLifeMultiplay: the game-over checks that Think
//! runs, GoToIntermission, ChangeLevel, and the intermission part of PlayerThink. The game is not
//! career, so the `!IsCareer` branches run.

use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{AlertType, CvarHandle, CvarRef, EngineApi, MsgDest};
use gs_hooks::CombatHooks;

use super::{is_dormant, Rules};
use crate::consts::{IN_ATTACK, IN_ATTACK2, IN_DUCK, IN_JUMP, IN_USE, SVC_INTERMISSION};
use crate::entity::GameState;
use crate::mapcycle;
use crate::player::Player;
use crate::util_log_printf;

/// `MAX_INTERMISSION_TIME`: the longest the intermission lasts, in seconds.
const MAX_INTERMISSION_TIME: i32 = 120;

/// The bounds check of mp_chattime, run by GoToIntermission and CheckGameOver. A value under 1
/// becomes 1, and one over 120 becomes 120; both are written back to the cvar.
fn bound_chattime(eng: &mut dyn EngineApi, chattime: CvarHandle) {
    let chattime = CvarRef::Handle(chattime);
    let time = eng.cvar_get_float(chattime) as i32;
    if time < 1 {
        eng.cvar_set_string(chattime, "1");
    } else if time > MAX_INTERMISSION_TIME {
        eng.cvar_set_string(chattime, "120");
    }
}

/// The cycle in the file that mapcyclefile names. A missing or empty file leaves no items.
pub(super) fn load_map_cycle(eng: &mut dyn EngineApi) -> mapcycle::MapCycle {
    let file = eng.cvar_get_string(CvarRef::Name("mapcyclefile"));
    let file = file.to_string();
    let text = eng.load_file(&file).unwrap_or_default();
    let max_players = eng.max_clients() as i32;
    let cycle = {
        let valid = |name: &str| eng.is_map_valid(name);
        mapcycle::parse(&text, max_players, valid)
    };
    for map in &cycle.skipped {
        let text = format!("Skipping {map} from mapcycle, not a valid map\n");
        eng.alert_message(AlertType::Console, &text.raw());
    }
    cycle
}

impl Rules {
    /// The intermission has begun.
    pub(crate) fn is_game_over(&self) -> bool {
        self.game_over
    }

    /// The game-over checks Think runs first, in the order. True when one of them ended the frame,
    /// so Think returns.
    pub(super) fn check_game_over_chain(
        &mut self,
        eng: &mut dyn EngineApi,
        players: &BTreeMap<u16, Player>,
        state: &mut GameState,
        hooks: &CombatHooks,
        now: f32,
    ) -> bool {
        self.check_game_over(eng, players, state, hooks, now)
            || self.check_time_limit(eng, state, hooks, now)
            || self.check_frag_limit(eng, players, state, hooks, now)
            || self.check_max_rounds(eng, hooks, now)
            || self.check_win_limit(eng, hooks, now)
    }

    /// Once the intermission has
    /// begun it ends the level as soon as the chattime is over, and is always true.
    fn check_game_over(
        &mut self,
        eng: &mut dyn EngineApi,
        players: &BTreeMap<u16, Player>,
        state: &mut GameState,
        hooks: &CombatHooks,
        now: f32,
    ) -> bool {
        if !self.game_over {
            return false;
        }
        bound_chattime(eng, self.cvars.chattime);
        self.intermission_end =
            self.intermission_start + eng.cvar_get_float(CvarRef::Handle(self.cvars.chattime));
        // `|| IsMultiplayer()` is always true here, so the wait for a button press, for an
        // empty server or for MAX_INTERMISSION_TIME never holds the change back.
        if self.intermission_end < now {
            self.change_level(eng, players, state, hooks);
        }
        true
    }

    /// A negative mp_timelimit is set to 0 and nothing ends. mp_timeleft follows the clock once
    /// per second.
    fn check_time_limit(
        &mut self,
        eng: &mut dyn EngineApi,
        state: &mut GameState,
        hooks: &CombatHooks,
        now: f32,
    ) -> bool {
        let limit = eng.cvar_get_float(CvarRef::Handle(self.cvars.timelimit));
        if limit < 0.0 {
            eng.cvar_set_float(CvarRef::Handle(self.cvars.timelimit), 0.0);
            return false;
        }
        let mut remaining = 0;
        if limit != 0.0 {
            // The compare and the subtraction use the sum before it is rounded to a float.
            let time_limit = f64::from(self.game_start_time) + f64::from(limit) * 60.0;
            self.time_limit = time_limit as f32;
            remaining = (time_limit - f64::from(now)) as i32;
            if f64::from(now) >= time_limit {
                eng.alert_message(
                    AlertType::Console,
                    b"Changing maps because time limit has been met\n",
                );
                self.go_to_intermission(eng, hooks, now);
                return true;
            }
        }
        if remaining != state.last_time {
            state.last_time = remaining;
            let left = format!("{:02}:{:02}", remaining / 60, remaining % 60);
            eng.cvar_set_string(CvarRef::Handle(self.cvars.timeleft), &left);
        }
        false
    }

    /// A player with mp_fraglimit frags ends the game. Until then mp_fragsleft holds the frags
    /// the leader still needs.
    fn check_frag_limit(
        &mut self,
        eng: &mut dyn EngineApi,
        players: &BTreeMap<u16, Player>,
        state: &mut GameState,
        hooks: &CombatHooks,
        now: f32,
    ) -> bool {
        let limit = eng.cvar_get_float(CvarRef::Handle(self.cvars.fraglimit));
        let mut remaining = 0;
        if limit >= 1.0 {
            remaining = limit as i32;
            for &ent in players.keys() {
                let Some(frags) = eng.ent(ent).map(|v| v.frags) else {
                    continue;
                };
                if is_dormant(eng, ent) {
                    continue;
                }
                if frags >= limit {
                    eng.alert_message(
                        AlertType::Console,
                        b"Changing maps because frag limit has been met\n",
                    );
                    self.go_to_intermission(eng, hooks, now);
                    return true;
                }
                remaining = remaining.min((f64::from(limit) - f64::from(frags)) as i32);
            }
        }
        if remaining != state.last_frags {
            state.last_frags = remaining;
            eng.cvar_set_string(
                CvarRef::Handle(self.cvars.fragsleft),
                &remaining.to_string(),
            );
        }
        false
    }

    fn check_max_rounds(&mut self, eng: &mut dyn EngineApi, hooks: &CombatHooks, now: f32) -> bool {
        if self.max_rounds != 0 && self.total_rounds_played >= self.max_rounds {
            eng.alert_message(
                AlertType::Console,
                b"Changing maps due to maximum rounds have been met\n",
            );
            self.go_to_intermission(eng, hooks, now);
            return true;
        }
        false
    }

    /// A team has the round wins, and leads the other by the win difference.
    fn check_win_limit(&mut self, eng: &mut dyn EngineApi, hooks: &CombatHooks, now: f32) -> bool {
        let wins = self.max_rounds_won;
        if wins != 0 && (self.ct_wins >= wins || self.t_wins >= wins) {
            let diff = self.round_win_difference;
            if self.ct_wins - self.t_wins >= diff || self.t_wins - self.ct_wins >= diff {
                eng.alert_message(
                    AlertType::Console,
                    b"Changing maps...one team has won the specified number of rounds\n",
                );
                self.go_to_intermission(eng, hooks, now);
                return true;
            }
        }
        false
    }

    /// It sends SVC_INTERMISSION to every client and starts the intermission clock.
    pub(crate) fn go_to_intermission(
        &mut self,
        eng: &mut dyn EngineApi,
        hooks: &CombatHooks,
        now: f32,
    ) {
        hooks.go_to_intermission.dispatch(&mut (), eng, |_, eng| {
            self.go_to_intermission_port(eng, now)
        });
    }

    fn go_to_intermission_port(&mut self, eng: &mut dyn EngineApi, now: f32) {
        if self.game_over {
            return;
        }
        let ct = format!(
            "Team \"CT\" scored \"{}\" with \"{}\" players\n",
            self.ct_wins, self.num_ct
        );
        util_log_printf(eng, &ct);
        let t = format!(
            "Team \"TERRORIST\" scored \"{}\" with \"{}\" players\n",
            self.t_wins, self.num_t
        );
        util_log_printf(eng, &t);
        eng.message(MsgDest::All, SVC_INTERMISSION, &[]);
        bound_chattime(eng, self.cvars.chattime);
        // `now + int(mp_chattime.value)`: the chattime is cut to an int here, unlike CheckGameOver.
        let chattime = eng.cvar_get_float(CvarRef::Handle(self.cvars.chattime)) as i32;
        self.intermission_end = now + chattime as f32;
        self.intermission_start = now;
        self.game_over = true;
        self.end_intermission_button_hit = false;
        // m_iSpawnPointCount_* = 0 is `team_full`'s look at `game_over`.
    }

    /// It picks the next map through the mapcycle, prints its console lines and
    /// calls CHANGE_LEVEL. The cycle is read again when mapcyclefile changes, and its cursor
    /// moves on every call. Its remaining rules become server commands after CHANGE_LEVEL.
    fn change_level(
        &mut self,
        eng: &mut dyn EngineApi,
        players: &BTreeMap<u16, Player>,
        state: &mut GameState,
        hooks: &CombatHooks,
    ) {
        hooks.change_level.dispatch(&mut (), eng, |_, eng| {
            self.change_level_port(eng, players, state, hooks)
        });
    }

    fn change_level_port(
        &mut self,
        eng: &mut dyn EngineApi,
        players: &BTreeMap<u16, Player>,
        state: &mut GameState,
        hooks: &CombatHooks,
    ) {
        let is_human = |&(&ent, p): &(&u16, &Player)| {
            !is_dormant(eng, ent) && !crate::questions::asked_bot(hooks, eng, ent, p)
        };
        let cur_players = players.iter().filter(is_human).count() as i32;
        let mapcfile = eng
            .cvar_get_string(CvarRef::Name("mapcyclefile"))
            .to_string();
        if !state.map_cycle.file.eq_ignore_ascii_case(&mapcfile) {
            state.map_cycle.file = mapcfile.clone();
            state.map_cycle.cycle = load_map_cycle(eng);
            if state.map_cycle.cycle.items.is_empty() {
                let text = format!("Unable to load map cycle file {mapcfile}\n");
                eng.alert_message(AlertType::Console, &text.raw());
            }
        }
        // `do_cycle && mapcycle.items`: the walk runs only with a cycle. Without one the first
        // map of the list is the default, de_dust.
        let has_cycle = !state.map_cycle.cycle.items.is_empty();
        let mut first = mapcycle::FALLBACK_MAP.to_string();
        let mut next = mapcycle::FALLBACK_MAP.to_string();
        let (mut min_players, mut max_players) = (0, 0);
        let mut rules = String::new();
        let mut commands = String::new();
        if has_cycle {
            // The walk starts from the current map, as szFirstMapInList is set to it.
            let current = eng.map_name().to_string();
            first = current.clone();
            let picked = {
                let valid = |name: &str| eng.is_map_valid(name);
                mapcycle::next_map(&state.map_cycle.cycle, &current, cur_players, valid)
            };
            state.map_cycle.cycle.next = picked.next;
            next = picked.map;
            (min_players, max_players) = (picked.min_players, picked.max_players);
            rules = picked.rules;
            commands = mapcycle::extract_command_string(&rules);
        }
        if !eng.is_map_valid(&next) {
            next = first;
        }
        self.game_over = true;
        eng.alert_message(AlertType::Console, &format!("CHANGE LEVEL: {next}\n").raw());
        if min_players != 0 || max_players != 0 {
            let text = format!(
                "PLAYER COUNT:  min {min_players} max {max_players} current {cur_players}\n"
            );
            eng.alert_message(AlertType::Console, &text.raw());
        }
        if !rules.is_empty() {
            eng.alert_message(AlertType::Console, &format!("RULES:  {rules}\n").raw());
        }
        eng.change_level(&next, None);
        if !commands.is_empty() {
            eng.server_command(&commands);
        }
    }

    /// During the intermission a button press, by a player not in a career, ends the wait once the
    /// minimum time has passed. The attack, use and jump state of the player is then cleared.
    pub(crate) fn player_think_game_over(
        &mut self,
        player: &mut Player,
        eng: &mut dyn EngineApi,
        ent: u16,
    ) {
        if !self.game_over {
            return;
        }
        let pressed = player.button_pressed;
        if pressed & (IN_DUCK | IN_ATTACK | IN_ATTACK2 | IN_USE | IN_JUMP) != 0 {
            self.end_intermission_button_hit = true;
        }
        player.button_pressed = 0;
        player.button_released = 0;
        if let Some(v) = eng.ent_mut(ent) {
            v.button = 0;
        }
    }
}
