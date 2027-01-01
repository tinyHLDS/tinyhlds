//! How many bots there are, and how one gets in: the quota that StartFrame keeps, the
//! `bot_add` commands, and the join of a new bot.

use gs_proto::text::Text as _;
use std::sync::Arc;

use gs_hooks::surface::{AlertType, CvarHandle, CvarRef, EngineApi, EntVars, PlayerCmd};

use super::body::Bot;
use super::profile::{BotProfile, ProfileTeam};
use super::zones::Level;
use super::{body, util, Cvars};
use crate::multiplay::is_dormant;
use crate::player::death::set_player_model;
use crate::player::{join, Joining, Menu, Player, Team, FL_CLIENT, FL_FAKECLIENT};
use crate::{combat_of, Game};

/// MODEL number of a bot whose profile names no skin: past the last one, so the join draws one.
const SKIN_ANY: i32 = 6;
/// Seconds between two looks at the quota.
const QUOTA_INTERVAL: f64 = 0.3;

impl Game {
    /// The move of the next bot that has one now, in slot order. None ends the frame, after
    /// the look at the quota.
    pub(crate) fn bot_frame(&mut self, eng: &mut dyn EngineApi) -> Option<PlayerCmd> {
        self.tell_round_news(eng);
        // debug smoke grenade visualization, before the first bot of the frame thinks
        let bots = &self.state.bots;
        if bots.cursor == 0 && bots.cvar(eng, |c| c.debug) == 5.0 {
            bots.smokes.draw(eng, self.state.hostage_beam_sprite);
        }
        loop {
            let cursor = self.state.bots.cursor;
            let mut bots = self.players.range(cursor..);
            let scripted = &self.state.bots.scripted;
            let moves = |ent, p: &Player| p.bot.is_some() || scripted.contains_key(&ent);
            let next = bots.find(|&(&ent, p)| moves(ent, p) && !is_dormant(eng, ent));
            let Some((&ent, _)) = next else {
                break;
            };
            self.state.bots.cursor = ent + 1;
            if let Some(own) = self.state.bots.scripted.get_mut(&ent) {
                return Some(own.next(eng.time()));
            }
            let (state, mut actors) = self.split();
            let cmd = body::think(state, &mut actors, eng, ent);
            if cmd.is_some() {
                return cmd;
            }
        }
        self.state.bots.cursor = 0;
        self.state.bots.minds.collect();
        self.state.bots.smokes.expire(eng.time());
        self.monitor_bot_cvars(eng);
        // debug zone extent visualization
        let bots = &self.state.bots;
        if bots.cvar(eng, |c| c.debug) == 5.0 {
            for zone in &bots.map.zones {
                util::draw_box(
                    eng,
                    self.state.hostage_beam_sprite,
                    &zone.extent,
                    1,
                    [255, 100, 0],
                );
            }
        }
        None
    }

    /// Not ported: the mesh editor of `bot_nav_edit`.
    fn monitor_bot_cvars(&mut self, eng: &mut dyn EngineApi) {
        if eng.time() >= self.state.bots.next_cvar_check {
            let sprite = self.state.hostage_beam_sprite;
            let bots = &mut self.state.bots;
            if bots.cvar(eng, |c| c.show_danger) != 0.0 {
                let (now, map) = (eng.time(), &mut bots.map);
                let level = &mut Level::of(eng, &bots.phrases).drawn(sprite);
                map.danger.draw(&map.nav, now, level);
            }
            self.maintain_bot_quota(eng);
            self.state.bots.next_cvar_check = crate::plus(eng.time(), QUOTA_INTERVAL);
        }
    }

    /// Adds or kicks at most one bot.
    fn maintain_bot_quota(&mut self, eng: &mut dyn EngineApi) {
        if !self.state.bots.allowed() || self.state.bots.is_learning_map() {
            return;
        }
        let players = &self.players;
        let occupied = util::bots_in_game(eng, players);
        let desired = self.wanted_bots(eng, occupied);
        if occupied > 0 && desired == occupied && self.kick_from_bigger_team(eng) {
            return;
        }
        if desired > occupied {
            let spawns = &self.state.spawn_points;
            let hooks = combat_of(&mut self.combat_hooks);
            let rules = &self.rules;
            let mut full = |team| rules.team_full(eng, Some(team), spawns, hooks);
            if !full(Team::Terrorist) || !full(Team::CounterTerrorist) {
                self.bot_add_command(eng, ProfileTeam::Any, None, false);
            }
        } else if desired < occupied {
            self.kick_for_quota(eng);
        }
    }

    /// The number of bots that the cvars ask for now.
    fn wanted_bots(&self, eng: &dyn EngineApi, occupied: i32) -> i32 {
        let (bots, players) = (&self.state.bots, &self.players);
        let quota = bots.cvar(eng, |c| c.quota);
        let humans = util::humans_in_game(eng, players, false, false);
        let playing = util::humans_in_game(eng, players, true, true);
        // Once the round is far enough that a new player joins dead, we play with what we've
        // been dealt.
        let closed = !self.rules.is_round_infinite(eng)
            && self.rules.is_game_started()
            && !self.rules.is_round_over()
            && !self.rules.may_join_late(eng);
        let mut desired = match bots.cvar_string(eng, |c| c.quota_mode) {
            "fill" | "match" if closed => occupied,
            "fill" => (quota as i32 - playing).max(0),
            "match" => ((f64::from(quota) * f64::from(playing)) as i32).max(0),
            _ => quota as i32,
        };
        // wait for a player to join, if necessary
        let after = bots.cvar(eng, |c| c.join_after_player);
        let nobody = playing == 0
            && (after == 1.0 || after == 2.0 && util::spectators_in_game(eng, players) == 0);
        if nobody || bots.cvar(eng, |c| c.join_delay) as i32 as f32 > eng.time() {
            desired = 0;
        }
        // if bots will auto-vacate, we need to keep one slot open to allow players to join
        let vacate = i32::from(bots.cvar(eng, |c| c.auto_vacate) > 0.0);
        desired.min(i32::from(eng.max_clients()) - (humans + vacate))
    }

    /// The balance step of MaintainBotQuota: while new players still spawn, a bot leaves the team
    /// that is two or more ahead. Returns whether one did.
    fn kick_from_bigger_team(&mut self, eng: &mut dyn EngineApi) -> bool {
        let rules = &mut self.rules;
        let infinite = rules.is_round_infinite(eng);
        let open = infinite || rules.is_game_started() && rules.may_join_late(eng);
        if !open || !rules.balances_teams(eng) {
            return false;
        }
        let alive = rules.initialize_player_counts(eng, &self.players);
        let wanted = self.state.bots.cvar_string(eng, |c| c.join_team);
        if wanted == "T" || wanted == "CT" {
            return false;
        }
        let team = if alive.alive_t > rules.num_ct + 1 {
            Team::Terrorist
        } else if alive.alive_ct > rules.num_t + 1 {
            Team::CounterTerrorist
        } else {
            return false;
        };
        util::kick_bot_from_team(eng, &self.players, Some(team))
    }

    /// The kick step of MaintainBotQuota.
    fn kick_for_quota(&self, eng: &mut dyn EngineApi) {
        // first remove any unassigned bots
        if util::kick_bot_from_team(eng, &self.players, None) {
            return;
        }
        // then one of the bigger team, else of the team that's winning
        let rules = &self.rules;
        let ahead = (rules.num_t - rules.num_ct).signum();
        let ahead = if ahead == 0 {
            rules.t_wins - rules.ct_wins
        } else {
            ahead
        };
        let first = if ahead > 0 || ahead == 0 && eng.random_long(0, 1) != 0 {
            Team::Terrorist
        } else {
            Team::CounterTerrorist
        };
        let other = match first {
            Team::Terrorist => Team::CounterTerrorist,
            Team::CounterTerrorist => Team::Terrorist,
        };
        if util::kick_bot_from_team(eng, &self.players, Some(first))
            || util::kick_bot_from_team(eng, &self.players, Some(other))
        {
            util::echo(eng, "These bots kicked to maintain quota.\n");
        }
    }

    /// One bot joins: the one called `name`, else a random one.
    pub(super) fn bot_add_command(
        &mut self,
        eng: &mut dyn EngineApi,
        mut team: ProfileTeam,
        name: Option<&str>,
        from_console: bool,
    ) {
        if self.state.bots.is_learning_map() {
            return;
        }
        let bots = &self.state.bots;
        let Some(cvars) = bots.cvars else {
            return;
        };
        let profile = if let Some(name) = name {
            if util::is_name_taken(eng, &self.players, name, false) {
                util::echo(eng, &format!("Error - {name} is already in the game.\n"));
                return;
            }
            let profile = bots.profiles.profile(name, team);
            if profile.is_none() {
                util::echo(eng, &format!("Error - no profile for '{name}' exists.\n"));
            }
            profile
        } else {
            if team == ProfileTeam::Any {
                let wanted = self.bot_join_team(eng).or_else(|| {
                    let spawns = &self.state.spawn_points;
                    self.rules
                        .select_default_team(eng, spawns, combat_of(&mut self.combat_hooks))
                });
                team = match wanted {
                    Some(Team::Terrorist) => ProfileTeam::Terrorist,
                    Some(Team::CounterTerrorist) => ProfileTeam::Ct,
                    None => ProfileTeam::Any,
                };
            }
            let difficulty = cvars.difficulty_level(eng);
            let taken = util::taken_names(eng, &self.players);
            let profile = bots.profiles.random_profile(eng, difficulty, team, |name| {
                taken.iter().any(|taken| taken == name)
            });
            if profile.is_none() {
                let text = "All bot profiles at this difficulty level are in use.\n";
                util::echo(eng, text);
                if !from_console {
                    lower(eng, cvars);
                }
            }
            profile
        };
        let Some(profile) = profile else {
            return;
        };
        let joined = self.add_bot(eng, profile, team);
        if joined && from_console {
            // increase the bot quota to account for manually added bot
            let quota = value(eng, cvars) + 1.0;
            let quota = (quota as i32).clamp(0, i32::from(eng.max_clients()));
            eng.cvar_set_float(CvarRef::Handle(cvars.quota), quota as f32);
        } else if !joined && !from_console {
            lower(eng, cvars);
        }
    }

    /// The team that `bot_join_team` names.
    fn bot_join_team(&self, eng: &dyn EngineApi) -> Option<Team> {
        let name = self.state.bots.cvar_string(eng, |c| c.join_team);
        if name.eq_ignore_ascii_case("T") {
            Some(Team::Terrorist)
        } else if name.eq_ignore_ascii_case("CT") {
            Some(Team::CounterTerrorist)
        } else {
            None
        }
    }

    /// The bot connects, then picks its team and its skin as a player does.
    fn add_bot(
        &mut self,
        eng: &mut dyn EngineApi,
        profile: Arc<BotProfile>,
        team: ProfileTeam,
    ) -> bool {
        let team = match team {
            ProfileTeam::Terrorist => Some(Team::Terrorist),
            ProfileTeam::Ct => Some(Team::CounterTerrorist),
            ProfileTeam::Any => self.bot_join_team(eng).or_else(|| {
                let spawns = &self.state.spawn_points;
                self.rules
                    .select_default_team(eng, spawns, combat_of(&mut self.combat_hooks))
            }),
        };
        let spawns = &self.state.spawn_points;
        let hooks = combat_of(&mut self.combat_hooks);
        let open = team.filter(|&team| !self.rules.team_full(eng, Some(team), spawns, hooks));
        let Some(team) = open else {
            util::echo(eng, "Could not add bot to the game: Team is full\n");
            return false;
        };
        if self.rules.team_stacked(eng, Some(team), 0, hooks) {
            util::echo(
                eng,
                "Could not add bot to the game: Team is stacked (to disable this check, set \
                 mp_limitteams and mp_autoteambalance to zero and restart the round).\n",
            );
            return false;
        }
        let Some(ent) = self.create_bot(eng, &profile) else {
            return false;
        };
        eng.set_client_key_value(ent, "*bot", "1");
        let name = self.names.get(&ent).cloned().unwrap_or_default();
        let skin = match profile.skin {
            0 => SKIN_ANY,
            skin => skin,
        };
        if !self.join(eng, ent, team, &name, skin) {
            util::kick(eng, &name);
            util::echo(eng, "Could not add bot to the game.\n");
            return false;
        }
        let text = format!("Added bot {name} to server\n");
        eng.alert_message(AlertType::Console, &text.raw());
        true
    }

    /// With the ClientPutInServer that follows, which every new client gets.
    fn create_bot(&mut self, eng: &mut dyn EngineApi, profile: &Arc<BotProfile>) -> Option<u16> {
        let (clients, slots) = (util::in_game(eng, &self.players).count(), eng.max_clients());
        if clients >= usize::from(slots) {
            let text =
                format!("Unable to create bot: Server is full ({clients}/{slots} clients).\n");
            util::echo(eng, &text);
            return None;
        }
        let bots = &mut self.state.bots;
        let name = util::construct_net_name(bots.cvar_string(eng, |c| c.prefix), profile);
        let Some(ent) = eng.create_fake_client(&name) else {
            let text = "Unable to create bot: pfnCreateFakeClient() returned null.\n";
            util::echo(eng, text);
            return None;
        };
        let name = self.seat_fake(eng, ent);
        let bots = &mut self.state.bots;
        let profile = Arc::clone(profile);
        bots.add_listener(ent, profile.teamwork);
        let hostages = &self.state.hostages;
        let hooks = combat_of(&mut self.combat_hooks);
        let bot = Bot::new(hooks, bots, hostages, eng, ent, profile, &name);
        self.names.insert(ent, name);
        self.put_client_in_server(eng, ent, Some(Box::new(bot)));
        Some(ent)
    }

    /// Clears the edict of a new fake client. Returns its name.
    fn seat_fake(&mut self, eng: &mut dyn EngineApi, ent: u16) -> String {
        // The engine tells the game of the new userinfo (CreateFakeClient_internal), whose model is
        // "gordon". A player that left is still on the edict and gets its model.
        if let Some(left) = self.left.get(&ent) {
            set_player_model(
                eng,
                ent,
                "gordon",
                left.team,
                left.model,
                combat_of(&mut self.combat_hooks),
            );
        }
        let mut name = String::new();
        if let Some(v) = eng.ent_mut(ent) {
            name = std::mem::take(&mut v.netname);
            *v = EntVars {
                netname: name.clone(),
                flags: FL_FAKECLIENT | FL_CLIENT,
                ..EntVars::default()
            };
        }
        name
    }

    /// The fake client `ent` of a plugin joins `team`. It has no mind: it repeats the
    /// command that the plugin gave it last.
    pub(crate) fn seat_scripted(
        &mut self,
        eng: &mut dyn EngineApi,
        ent: u16,
        team: Team,
    ) -> Result<(), String> {
        let name = self.seat_fake(eng, ent);
        self.names.insert(ent, name.clone());
        self.put_client_in_server(eng, ent, None);
        eng.set_client_key_value(ent, "*bot", "1");
        self.state
            .bots
            .scripted
            .insert(ent, Scripted::new(eng, ent));
        if !self.join(eng, ent, team, &name, SKIN_ANY) {
            let id = eng.player_userid(ent);
            eng.server_command(&format!("kick #{id}\n"));
            return Err("the team is full".to_string());
        }
        Ok(())
    }

    /// The new player `ent` picks its team and its looks.
    fn join(
        &mut self,
        eng: &mut dyn EngineApi,
        ent: u16,
        team: Team,
        name: &str,
        skin: i32,
    ) -> bool {
        if let Some(player) = self.players.get_mut(&ent) {
            player.menu = Menu::ChooseTeam;
            player.joining = Joining::PickingTeam;
        }
        let spawns = self.state.spawn_points.clone();
        let hooks = combat_of(&mut self.combat_hooks);
        let ctx = join::JoinCtx {
            spawns: &spawns,
            name,
            hooks,
            skip_menu: false,
        };
        let slot = match team {
            Team::Terrorist => join::SLOT_TERRORIST,
            Team::CounterTerrorist => join::SLOT_CT,
        };
        let (state, players) = (&mut self.state, &mut self.players);
        let rules = &mut self.rules;
        if !join::choose_team(
            state, players, eng, &self.ids, ent, rules, &ctx, slot, hooks,
        ) {
            return false;
        }
        join::choose_appearance(state, players, eng, &self.ids, ent, rules, skin, hooks);
        true
    }
}

/// The command of a plugin's fake client.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Scripted {
    pub(crate) cmd: PlayerCmd,
    /// When it last went out. What a whole number of milliseconds leaves over stays in here.
    last: f64,
}

impl Scripted {
    fn new(eng: &dyn EngineApi, ent: u16) -> Scripted {
        let cmd = PlayerCmd {
            ent,
            ..PlayerCmd::default()
        };
        let last = f64::from(eng.time());
        Scripted { cmd, last }
    }

    /// The command of this frame, which lasts since the last one.
    fn next(&mut self, now: f32) -> PlayerCmd {
        let passed = (f64::from(now) - self.last) * 1000.0;
        let msec = passed.clamp(0.0, 255.0) as u8;
        // After a longer stop it does not catch up.
        self.last = if passed > 255.0 {
            f64::from(now)
        } else {
            self.last + f64::from(msec) / 1000.0
        };
        PlayerCmd { msec, ..self.cmd }
    }
}

/// `bot_quota` as it is now.
pub(super) fn value(eng: &dyn EngineApi, cvars: Cvars) -> f32 {
    eng.cvar_get_float(CvarRef::Handle(cvars.quota))
}

/// One bot less, so that the server does not try to add the same bot again and again.
pub(super) fn lower(eng: &mut dyn EngineApi, cvars: Cvars) {
    let quota = value(eng, cvars);
    let (lower, most) = ((quota - 1.0) as i32, quota as i32);
    set(eng, cvars.quota, clamp(lower, 0, most));
}

pub(super) fn set(eng: &mut dyn EngineApi, cvar: CvarHandle, value: i32) {
    eng.cvar_set_float(CvarRef::Handle(cvar), value as f32);
}

/// `clamp`, which takes a maximum below the minimum.
fn clamp(value: i32, min: i32, max: i32) -> i32 {
    if value > max {
        max
    } else {
        value.max(min)
    }
}
