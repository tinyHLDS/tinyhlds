//! The server commands `bot_*` and `entity_dump`, and what `bot_mimic` does with the commands
//! of the human it names.

use crate::combat_of;
use gs_hooks::surface::{EngineApi, GameDll};
use gs_hooks::CombatHooks;
use std::collections::BTreeMap;

use super::profile::ProfileTeam;
use super::{quota, util, Cvars};
use crate::combat::damage::HITGROUP_GENERIC;
use crate::combat::killed::{killed, Gib};
use crate::maprules::{hud_message_all, TextParms};
use crate::player::{Player, DEAD_NO};
use crate::Game;

/// The commands of CCSBotManager::AddServerCommands that this server has.
pub(super) const NAMES: [&str; 12] = [
    "bot_about",
    "bot_add",
    "bot_add_t",
    "bot_add_ct",
    "bot_kill",
    "bot_kick",
    "bot_knives_only",
    "bot_pistols_only",
    "bot_snipers_only",
    "bot_all_weapons",
    "entity_dump",
    "bot_nav_analyze",
];

/// The engine keeps a command that it has from the last map, and says nothing about it.
pub(super) fn add_server_commands(eng: &mut dyn EngineApi) {
    for name in NAMES {
        eng.add_server_command(name);
    }
}

const RULER: &str = "--------------------------------------------------------------------------";

/// The weapons a `bot_*_only` command allows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Allowed {
    Knives,
    Pistols,
    Snipers,
    All,
}

impl Game {
    /// Runs the bot command `args[0]`. False when there is none of that name, and on a server that
    /// started without bots, which adds none.
    pub(crate) fn bot_command(&mut self, eng: &mut dyn EngineApi, args: &[&str]) -> bool {
        let Some((&name, args)) = args.split_first() else {
            return false;
        };
        let known = NAMES.iter().any(|known| known.eq_ignore_ascii_case(name));
        let Some(cvars) = self.state.bots.cvars.filter(|_| known) else {
            return false;
        };
        if self.state.bots.server_active {
            self.server_command(eng, cvars, name, args);
        }
        true
    }

    /// The engine finds a command in any letter case, this compares the case too.
    /// Not ported: the commands that edit the mesh in the game.
    fn server_command(&mut self, eng: &mut dyn EngineApi, cvars: Cvars, name: &str, args: &[&str]) {
        let first = args.first().copied();
        match name {
            "bot_about" => self.bot_about(eng),
            "bot_add" => self.bot_add_command(eng, ProfileTeam::Any, first, true),
            "bot_add_t" => self.bot_add_command(eng, ProfileTeam::Terrorist, first, true),
            "bot_add_ct" => self.bot_add_command(eng, ProfileTeam::Ct, first, true),
            "bot_kill" => {
                for ent in self.slots_in_game(eng) {
                    let living = eng
                        .ent(ent)
                        .is_some_and(|v| i32::from(v.deadflag) == DEAD_NO);
                    if living && self.named_bot(eng, ent, first).is_some() {
                        self.kill_bot(eng, ent);
                    }
                }
            }
            "bot_kick" => self.bot_kick(eng, cvars, first),
            "bot_knives_only" => allow_weapons(eng, cvars, Allowed::Knives),
            "bot_pistols_only" => allow_weapons(eng, cvars, Allowed::Pistols),
            "bot_snipers_only" => allow_weapons(eng, cvars, Allowed::Snipers),
            "bot_all_weapons" => allow_weapons(eng, cvars, Allowed::All),
            "bot_nav_analyze" => self.state.bots.analysis_requested = true,
            "entity_dump" => print_all_entities(eng),
            _ => {}
        }
    }

    fn bot_about(&mut self, eng: &mut dyn EngineApi) {
        let text = format!(
            "\n{RULER}\nThe Official Counter-Strike Bot V1.50\nCreated by Michael S. Booth\n\
             Web: www.turtlerockstudios.com\\csbot\nE-mail: csbot@turtlerockstudios.com\n\
             {RULER}\n\n"
        );
        util::echo(eng, &text);
        let hooks = combat_of(&mut self.combat_hooks);
        hint_to_all_players(hooks, eng, &self.players, &text);
    }

    /// The clients that a command walks, in slot order.
    fn slots_in_game(&self, eng: &dyn EngineApi) -> Vec<u16> {
        util::in_game(eng, &self.players)
            .map(|(ent, _)| ent)
            .collect()
    }

    /// The name of `ent` when it is a bot that a command names: every one without a name or
    /// with `all`.
    fn named_bot(
        &mut self,
        eng: &mut dyn EngineApi,
        ent: u16,
        name: Option<&str>,
    ) -> Option<String> {
        let player = self.players.get(&ent)?;
        let hooks = combat_of(&mut self.combat_hooks);
        if !crate::questions::asked_bot(hooks, eng, ent, player) {
            return None;
        }
        let named = name.is_none_or(|name| name == "all" || name == player.netname);
        named.then(|| player.netname.clone())
    }

    fn kill_bot(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        let (state, mut actors) = self.split();
        if let Some(player) = actors.players.get_mut(&ent) {
            player.last_hit_group = HITGROUP_GENERIC;
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.health = 0.0;
        }
        // The null entity is the world, so the bot loses no frag.
        killed(state, &mut actors, eng, ent, None, 0, Gib::Never);
        actors.rules.vip_killed_self(ent);
    }

    fn bot_kick(&mut self, eng: &mut dyn EngineApi, cvars: Cvars, name: Option<&str>) {
        let all = name.is_none_or(|name| name == "all");
        let fill = self.state.bots.cvar_string(eng, |c| c.quota_mode) == "fill";
        for ent in self.slots_in_game(eng) {
            let Some(netname) = self.named_bot(eng, ent, name) else {
                continue;
            };
            util::kick(eng, &netname);
            // adjust bot quota so kicked bot is not immediately added back in
            if all || !fill {
                quota::lower(eng, cvars);
            }
        }
        if all || quota::value(eng, cvars) < 0.0 {
            quota::set(eng, cvars.quota, 0);
        }
    }

    /// The bots that mimic a human run its commands too, with the first argument only.
    pub(crate) fn mimic_client_command(&mut self, eng: &mut dyn EngineApi, ent: u16, cmd: &str) {
        let Some(player) = self.players.get(&ent) else {
            return;
        };
        let hooks = combat_of(&mut self.combat_hooks);
        if crate::questions::asked_bot(hooks, eng, ent, player)
            || self.state.bots.cvar(eng, |c| c.mimic) != f32::from(ent)
        {
            return;
        }
        let line = format!(
            "{} \"{}\"",
            crate::cmd_argv(cmd, 0),
            crate::cmd_argv(cmd, 1)
        );
        for bot in self.slots_in_game(eng) {
            // A bot is FL_SPECTATOR, so no player, from its joining to its first spawn,
            if bot == ent || !crate::effects::is_player(eng, bot) {
                continue;
            }
            let Some(player) = self.players.get(&bot) else {
                continue;
            };
            let hooks = combat_of(&mut self.combat_hooks);
            if crate::questions::asked_bot(hooks, eng, bot, player) {
                self.client_command(eng, bot, &line);
            }
        }
    }
}

/// The `bot_allow_` cvars that the original sets, in its order.
fn allow_weapons(eng: &mut dyn EngineApi, cvars: Cvars, allowed: Allowed) {
    let all = allowed == Allowed::All;
    for (cvar, on) in [
        (cvars.allow_pistols, allowed != Allowed::Knives),
        (cvars.allow_shotguns, all),
        (cvars.allow_sub_machine_guns, all),
        (cvars.allow_rifles, all),
        (cvars.allow_machine_guns, all),
        (cvars.allow_grenades, all),
        (cvars.allow_snipers, all || allowed == Allowed::Snipers),
        (cvars.allow_shield, all),
    ] {
        quota::set(eng, cvar, i32::from(on));
    }
}

fn print_all_entities(eng: &mut dyn EngineApi) {
    for ent in 1..u16::MAX {
        let name = eng.ent(ent).map(|v| v.classname.as_str()).unwrap_or("");
        if !name.is_empty() {
            let line = format!("  {name}\n");
            util::echo(eng, &line);
        }
    }
}

/// A HUD text for everybody, not the hint queue of the players.
pub(super) fn hint_to_all_players(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    players: &BTreeMap<u16, Player>,
    text: &str,
) {
    let parms = TextParms {
        x: -1.0,
        y: -1.0,
        effect: 0,
        color1: [100, 255, 100, 0],
        color2: [255, 255, 255, 0],
        fade_in: 1.0,
        fade_out: 5.0,
        hold: 5.0,
        fx: 0.0,
        channel: 0,
    };
    hud_message_all(hooks, eng, players, &parms, text);
}
