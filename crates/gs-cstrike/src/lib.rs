//! The Counter-Strike game: its entities, weapons, rules and rounds, and the bodies of its
//! bots (their decisions are the Lua files in lua/bots).

#[cfg(test)]
mod action_tests;
pub mod actions;
mod actors;
mod airbox;
mod airtank;
#[cfg(test)]
mod data_tests;
use actors::Actors;
use gs_proto::text::Text as _;
mod ambient;
mod ammo_entity;
mod armoury;
mod beam;
mod bomb;
pub mod bots;
mod breakable;
mod brush;
mod buttons;
mod buy;
mod changelevel;
mod chargers;
mod chat;
#[cfg(test)]
mod class_hook_tests;
mod client_commands;
#[cfg(test)]
mod client_data_tests;
pub mod combat;
mod consts;
mod cycler;
mod decal;
mod doors;
mod effects;
mod entity;
mod entvars;
mod env_global;
mod explode;
mod factory;
mod fire;
mod fullpack;
mod functrain;
mod gib;
mod grenade;
mod hostage;
#[cfg(test)]
mod item_hook_tests;
mod items;
mod kind;
mod laser;
mod light;
mod localnav;
pub mod mapcycle;
mod maprules;
mod movers;
mod multiplay;
mod object_caps;
mod pathtrack;
mod plats;
mod player;
mod player_ents;
#[cfg(test)]
mod player_hook_tests;
mod point;
mod point_command;
mod pushable;
mod questions;
mod restrict;
mod rules;
mod save;
mod sentences;
mod shield;
#[cfg(test)]
mod shield_tests;
mod shooter;
mod small_ents;
mod spark;
mod spawnpoints;
mod sprite;
mod tank;
mod thighpack;
mod toggle;
mod tracktrain;
mod trigger;
mod trigger_misc;
mod trigger_random;
mod trigger_setorigin;
mod vehicle;
mod voice;
#[cfg(test)]
mod weapon_hook_tests;
mod weaponbox;
#[cfg(test)]
mod weaponbox_tests;
mod weapons;
mod world;

#[cfg(test)]
pub(crate) mod double;

use std::borrow::Cow;
use std::collections::BTreeMap;

use gs_hooks::info::info_value_for_key;
use gs_hooks::strtools::com_parse;
use gs_hooks::surface::{
    AlertType, ClientData, CvarRef, EngineApi, EntVars, EntityState, GameDll, MovementVersion,
    MsgDest, PlayerCmd, PmoveSettings, WeaponDataSet,
};

use gs_bsp::mathlib::angle_vectors;

use crate::kind::Kind;
use crate::player::{join, observer, Ids, Msg, Player, OBS_CHASE_FREE, OBS_NONE};

pub use entity::GameState;
pub use entvars::string_to_vector;
pub use spawnpoints::SpawnPoint;
pub use world::WorldInfo;

/// Besides returning the three axes, MAKE_VECTORS leaves them in `gpGlobals` for later game
/// calls.
pub(crate) fn make_vectors(angles: [f32; 3]) -> [[f32; 3]; 3] {
    let vectors = angle_vectors(angles);
    set_global_vectors(vectors);
    vectors
}

/// Writes `v_forward`, `v_right` and `v_up` of `gpGlobals`.
pub(crate) fn set_global_vectors(vectors: [[f32; 3]; 3]) {
    gs_hooks::surface::set_vectors(vectors);
    #[cfg(test)]
    TEST_VECTORS.set(vectors);
}

/// `v_forward`, `v_right` and `v_up` of `gpGlobals`, which the last MAKE_VECTORS left.
pub(crate) fn global_vectors() -> [[f32; 3]; 3] {
    #[cfg(test)]
    return TEST_VECTORS.get();
    #[cfg(not(test))]
    gs_hooks::surface::vectors()
}

// The unit tests run in threads of one process, where each test has its own globals.
#[cfg(test)]
thread_local! {
    static TEST_VECTORS: std::cell::Cell<[[f32; 3]; 3]> = const { std::cell::Cell::new([[0.0; 3]; 3]) };
}

/// `a + b` for a `b` that is still on the x87 stack: the sum is rounded once, when it is stored.
pub(crate) fn plus(a: f32, b: f64) -> f32 {
    (f64::from(a) + b) as f32
}

/// A server log line: the text cut to the 1023 bytes of its `char string[1024]`, then
/// `ALERT(at_logged, "%s", string)`. The cut is at byte 1023 exactly, as Q_vsnprintf cuts,
/// even inside a UTF-8 sequence.
pub(crate) fn util_log_printf(eng: &mut dyn EngineApi, text: impl AsRef<[u8]>) {
    let text = text.as_ref();
    eng.alert_message(AlertType::Logged, &text[..text.len().min(1023)]);
}

/// The team name the log lines carry for a team index (UNASSIGNED 0, TERRORIST 1, CT 2, SPECTATOR
/// 3): unassigned is "", where GetTeamName says UNASSIGNED.
pub(crate) fn get_team(team: u8) -> &'static str {
    match team {
        1 => "TERRORIST",
        2 => "CT",
        3 => "SPECTATOR",
        _ => "",
    }
}

/// The `%s<%i><%s>` head of a player in the log lines: STRING(pev->netname),
/// GETPLAYERUSERID(edict()) and GETPLAYERAUTHID(edict()). The callers add `<team>`.
pub(crate) fn log_name_id(eng: &mut dyn EngineApi, ent: u16, netname: &str) -> String {
    format!(
        "{netname}<{}><{}>",
        eng.player_userid(ent),
        eng.player_auth_id(ent)
    )
}

/// The `%s<%i><%s><%s>` player identity of the log lines, with GetTeam(m_iTeam) as its team.
pub(crate) fn log_player(eng: &mut dyn EngineApi, ent: u16, player: &Player) -> String {
    format!(
        "{}<{}>",
        log_name_id(eng, ent, &player.netname),
        get_team(player.team_index())
    )
}

/// The `"%s<%i><%s><TEAM>" triggered "EVENT"` log line of a player event whose team the
/// format string names, as the bomb and hostage lines do.
pub(crate) fn log_triggered(
    eng: &mut dyn EngineApi,
    ent: u16,
    netname: &str,
    team: &str,
    event: &str,
) {
    let who = log_name_id(eng, ent, netname);
    util_log_printf(eng, format!("\"{who}<{team}>\" triggered \"{event}\"\n"));
}

/// Stub game state. Keys are gathered per entity until its spawn call.
#[derive(Default)]
pub struct Game {
    keys: BTreeMap<u16, Vec<(String, String)>>,
    /// The stub players, by entity number. A missing one is a spectator.
    players: BTreeMap<u16, Player>,
    /// The map entities the game keeps, in tables.
    pub state: GameState,
    pub max_clients: u8,
    ids: Ids,
    /// The player names from the userinfo, by entity number (`name` key).
    names: BTreeMap<u16, String>,
    /// `m_bVGUIMenus` from the userinfo, by entity number (`_vgui_menus` key).
    vgui_menus: BTreeMap<u16, bool>,
    /// `m_bShowHints` from the userinfo, by entity number (`_ah` key).
    show_hints: BTreeMap<u16, bool>,
    /// `m_iAutoWepSwitch` from the userinfo, by entity number (`_cl_autowepswitch` key).
    auto_wep_switch: BTreeMap<u16, i32>,
    /// The player that a client which left leaves on its edict, until another client takes the
    /// slot. A bot that left leaves a new player (CCSBotManager::ClientDisconnect).
    left: BTreeMap<u16, Left>,
    /// The player a team has just voted off, until the engine drops it.
    voted_off: Option<player::vote::VotedOff>,
    /// The round clock and the wins of CHalfLifeMultiplay.
    rules: multiplay::Rules,
    /// The multiplay cvar handles, registered by `game_init`.
    cvars: multiplay::Cvars,
    /// The damage chains plugins hook (TraceAttack, TakeDamage, Killed). Plugins reach them
    /// through `combat_hooks_mut`. The `Mutex` keeps `Game` `Sync` (GameView needs it); the
    /// chains are never locked: `combat_of` takes them through `get_mut`, which needs `&mut`.
    combat_hooks: std::sync::Mutex<gs_hooks::CombatHooks>,
    /// StartFrame has passed its one game-over check, so its bot and EndFrame tail still runs.
    frame_active: bool,
}

/// What is asked of a player whose client has left.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Left {
    pub(crate) team: Option<player::Team>,
    /// `m_iTeam`, which tells SPECTATOR from UNASSIGNED.
    pub(crate) team_index: u8,
    pub(crate) model: player::ModelName,
}

/// The damage chains of a game, borrowed mutably. A `Mutex` only for `Sync`: `get_mut` takes
/// no lock, so a frame pays nothing for it.
fn combat_of(hooks: &mut std::sync::Mutex<gs_hooks::CombatHooks>) -> &mut gs_hooks::CombatHooks {
    hooks
        .get_mut()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Game {
    /// The damage chains, for a plugin host to register its Combat hooks on. An inherent
    /// method, not a GameDll one: a GameDll method would need a hooks.toml row.
    pub fn combat_hooks_mut(&mut self) -> &mut gs_hooks::CombatHooks {
        combat_of(&mut self.combat_hooks)
    }

    /// The name of the game folder, which decides AreRunningCZero.
    pub fn set_game_folder(&mut self, folder: &str) {
        self.state.czero = folder.eq_ignore_ascii_case("czero");
    }

    /// The global states of a saved game, each as name, level and state, in the order of the
    /// file, in place of those there are.
    pub fn restore_global_state<'a>(
        &mut self,
        globals: impl IntoIterator<Item = (&'a str, &'a str, i32)>,
    ) {
        self.state.global_state = Default::default();
        for (name, level, state) in globals {
            let state = entity::GlobalState::from_i32(state);
            self.state.global_state.entity_add(name, level, state);
        }
    }

    /// The game a level change starts from: fresh, but for what the DLL keeps in statics for as
    /// long as the process runs. `keep_globals` is for a `changelevel`: `map` runs
    /// ResetGlobalState, and `changelevel` does not.
    pub fn for_next_map(&self, keep_globals: bool) -> Game {
        let mut next = Game {
            cvars: self.cvars,
            ..Game::default()
        };
        next.state.cvars = self.state.cvars;
        next.rules.keep_camera_values_of(&self.rules);
        next.state.map_cycle = self.state.map_cycle.clone();
        next.state.last_time = self.state.last_time;
        next.state.last_frags = self.state.last_frags;
        next.state.sentences = self.state.sentences.clone();
        next.state.bots = self.state.bots.for_next_map();
        next.state.texture_types = self.state.texture_types.clone();
        next.state.debug_flags = self.state.debug_flags;
        next.state.logo_id = self.state.logo_id;
        next.state.voice = self.state.voice.for_next_map();
        next.state.coop = self.state.coop;
        next.state.czero = self.state.czero;
        next.state.map_start_deathmatch = self.state.map_start_deathmatch;
        next.state.rules_mode = self.state.rules_mode;
        next.state.next_hostage_model = self.state.next_hostage_model;
        if keep_globals {
            next.state.global_state = self.state.global_state.clone();
        }
        next
    }
}

/// Cmd_Argv(`index`) of a client command line, tokenized as the engine does (Cmd_TokenizeString;
/// gs-engine's cmd.rs has the same loop but is a dev-dependency here): a quoted run is one argument
/// with the quotes taken off, a `//` runs to the end of the line, and `{ } ',:` are
/// single-character tokens. Empty past the end.
fn cmd_argv(cmd: &str, index: usize) -> String {
    cmd_arg(cmd, index).unwrap_or_default()
}

/// `cmd_argv`, but None past the end, so that Cmd_Argc can be told.
fn cmd_arg(cmd: &str, index: usize) -> Option<String> {
    let cmd = cmd.raw();
    let mut at = 0;
    for _ in 0..index {
        at = cmd_token(&cmd, at)?.1;
    }
    cmd_token(&cmd, at).map(|(token, _)| token)
}

/// Cmd_Args: the rest of the line from the first argument on, as it was typed.
fn cmd_args(cmd: &str) -> Cow<'_, str> {
    let raw = cmd.raw();
    let next = cmd_token(&raw, 0).map_or(raw.len(), |(_, next)| next);
    let rest = &raw[next..];
    let blanks = rest
        .iter()
        .take_while(|&&c| c <= b' ' && c != b'\n')
        .count();
    let rest = &rest[blanks..];
    if rest.starts_with(b"\n") {
        return Cow::Borrowed("");
    }
    match raw {
        Cow::Borrowed(raw) => gs_proto::text::decode(&raw[raw.len() - rest.len()..]),
        Cow::Owned(_) => Cow::Owned(gs_proto::text::decode(rest).into_owned()),
    }
}

/// The token of the raw line `cmd` from the byte `at` on, and where the next one is read from.
/// None at the end of the line, and for a token that Cmd_TokenizeString finds too long.
fn cmd_token(cmd: &[u8], at: usize) -> Option<(String, usize)> {
    const TOO_LONG: usize = 515;
    let blanks = cmd[at..].iter().take_while(|&&c| c <= b' ' && c != b'\n');
    let at = at + blanks.count();
    if cmd[at..].starts_with(b"\n") {
        return None;
    }
    // COM_Parse reads on past a comment, also on the next line.
    let mut token = Vec::new();
    let next = com_parse(cmd, at, &mut false, &mut token)?;
    (token.len() < TOO_LONG).then(|| (gs_proto::text::decode_vec(token), next))
}

/// The value of `key` in a userinfo string (`\\key\\value\\key\\value`), empty without it.
fn info_value<'a>(info: &'a str, key: &str) -> Cow<'a, str> {
    let key = key.raw();
    match info.raw() {
        Cow::Borrowed(info) => gs_proto::text::decode(info_value_for_key(info, &key)),
        Cow::Owned(info) => gs_proto::text::decode(info_value_for_key(&info, &key))
            .into_owned()
            .into(),
    }
}

/// FL_DORMANT.
pub(crate) const FL_DORMANT: u32 = 1 << 31;

impl Game {
    /// With the `!IsGameOver` body of ClientDisconnect: the notice, the entity made dormant, and
    /// ClientDisconnected.
    fn client_disconnect_in_game(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        // STRING(pEntity->v.netname), which tinyhlds keeps by entity in `names`.
        let name = self.names.get(&ent).cloned().unwrap_or_default();
        player::hud::text_msg_all(
            eng,
            &self.ids,
            player::hud::HUD_PRINTNOTIFY,
            "#Game_disconnected",
            &[name.as_str()],
        );
        let origin = eng.ent_mut(ent).map(|v| {
            v.takedamage = 0;
            v.solid = 0;
            v.flags = FL_DORMANT;
            v.origin
        });
        if let Some(origin) = origin {
            eng.set_origin(ent, origin);
        }
        // ClientDisconnected: for a player (`if (pPlayer)`), it is dead, its score state goes to
        // every player, and the score, team and location are cleared for all. CheckWinConditions
        // runs either way. The player leaves the table in there.
        let bot = self.players.get(&ent).map(|p| p.bot.is_some());
        if bot.is_some() {
            self.client_disconnected_player(eng, ent);
        }
        // CCSBotManager::ClientDisconnect: only a bot has a learning to stop.
        if let Some(own) = bot {
            let hooks = combat_of(&mut self.combat_hooks);
            if crate::questions::is_bot(hooks, eng, ent, own) {
                self.state.bots.learner_left(eng, &self.ids, ent);
            }
        }
        self.state.bots.scripted.remove(&ent);
        // CheckWinConditions, with the player gone from the table.
        self.players.remove(&ent);
        let hooks = combat_of(&mut self.combat_hooks);
        self.rules
            .check_win_conditions(eng, &self.ids, &mut self.players, hooks);
    }

    /// The `if (pPlayer)` body of CHalfLifeMultiplay::ClientDisconnected, for client `ent`, which
    /// has a player.
    fn client_disconnected_player(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        if let Some(v) = eng.ent_mut(ent) {
            v.deadflag = player::DEAD_DEAD as u8;
        }
        // SetScoreboardAttributes, still with the bomb.
        rules::broadcast_score(
            eng,
            &self.ids,
            ent,
            &self.players,
            combat_of(&mut self.combat_hooks),
        );
        // The carrier's bomb is dropped.
        if self.players.get(&ent).is_some_and(|p| p.has_c4) {
            weaponbox::drop_player_item(
                &mut self.state,
                eng,
                &self.ids,
                &mut self.rules,
                &mut self.players,
                ent,
                "weapon_c4",
                combat_of(&mut self.combat_hooks),
            );
        }
        // Its defuser too.
        if self.players.get(&ent).is_some_and(|p| p.has_defuser) {
            let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
            thighpack::spawn_defuser(&mut self.state, eng, origin, None);
        }
        // m_pVIP = nullptr for the VIP.
        let is_vip = self.players.get(&ent).is_some_and(|p| p.is_vip);
        self.rules.vip_disconnected(is_vip);
        if let Some(player) = self.players.get_mut(&ent) {
            player.current_kick_vote = 0;
            self.rules.take_back_map_vote(player.map_vote);
        }
        player::hud::score_info(
            eng,
            &self.ids,
            gs_hooks::surface::MsgDest::All,
            ent,
            0,
            0,
            0,
        );
        player::hud::team_info(eng, &self.ids, gs_hooks::surface::MsgDest::All, ent, 0);
        eng.message(
            gs_hooks::surface::MsgDest::All,
            self.ids.get(player::Msg::Location),
            &[ent as u8, 0],
        );
        // GetTeam(m_iTeam), 3640, then FireTargets "game_playerleave", 3642, and the
        // "disconnected" log line, 3643.
        let who = log_player(eng, ent, &self.players[&ent]);
        let (state, mut actors) = self.split();
        fire::fire_targets(
            state,
            &mut actors,
            eng,
            "game_playerleave",
            Some(ent),
            Some(ent),
            kind::UseType::Toggle,
        );
        util_log_printf(eng, format!("\"{who}\" disconnected\n"));
        weapons::inventory::remove_all_items(state, &mut actors, eng, ent, true);
        // Gone from the table, the player is has_disconnected, so Observer_SetMode no longer takes
        // it as a target.
        self.players.remove(&ent);
        self.retarget_observers_of(eng, ent);
        make_dormant(eng, ent);
    }
}

/// The entity is hidden and does nothing. It is linked again, so that nothing touches it.
fn make_dormant(eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.flags |= FL_DORMANT;
    v.solid = consts::SOLID_NOT;
    v.movetype = consts::MOVETYPE_NONE;
    v.effects |= consts::EF_NODRAW;
    v.nextthink = 0.0;
    let origin = v.origin;
    eng.set_origin(ent, origin);
}

/// `cmd` with another name and first argument, the later arguments quoted as they were.
fn command_line(cmd: &str, name: &str, arg: &str) -> String {
    let mut line = format!("{name} \"{arg}\"");
    for i in 2.. {
        let next = cmd_argv(cmd, i);
        if next.is_empty() {
            break;
        }
        line.push_str(&format!(" \"{next}\""));
    }
    line
}

impl Game {
    /// InternalCommand under its chain, which gets the command and its first argument. A handler
    /// that changes one gives the command a new line; a stopped command counts as known.
    fn run_client_command(&mut self, eng: &mut dyn EngineApi, ent: u16, cmd: &str) -> bool {
        // The chain is out of the table while the call borrows the game.
        let chain = std::mem::take(&mut combat_of(&mut self.combat_hooks).internal_command);
        let mut handled = true;
        if chain.is_empty() {
            handled = self.internal_command(eng, ent, cmd);
        } else {
            let (name, arg) = (cmd_argv(cmd, 0), cmd_argv(cmd, 1));
            chain.dispatch(
                &mut (),
                eng,
                ent,
                &name,
                &arg,
                |_, eng, ent, a_name, a_arg| {
                    handled = if a_name == name && a_arg == arg {
                        self.internal_command(eng, ent, cmd)
                    } else {
                        let line = command_line(cmd, a_name, a_arg);
                        self.internal_command(eng, ent, &line)
                    };
                },
            );
        }
        combat_of(&mut self.combat_hooks).internal_command = chain;
        handled
    }

    /// A command of the first group runs before the bots that mimic the player hear it, so they
    /// do not do it too. False for an unknown command.
    fn internal_command(&mut self, eng: &mut dyn EngineApi, ent: u16, cmd: &str) -> bool {
        // ClientCommand_ cuts the name to 127 bytes. No command is that long, and the text for
        // an unknown one is shorter.
        let name = cmd_argv(cmd, 0);
        let arg = cmd_argv(cmd, 1);
        match name.as_str() {
            "say" | "say_team" => {
                let (state, mut actors) = self.split();
                chat::command(state, &mut actors, eng, ent, name == "say_team", cmd);
            }
            "fullupdate" => {
                let (state, mut actors) = self.split();
                client_commands::full_update(state, &mut actors, eng, ent);
            }
            "vote" => {
                let flags = CvarRef::Handle(self.cvars.vote_flags);
                let players = &mut self.players;
                if let Some(vote) =
                    player::vote::vote_command(eng, &self.ids, players, flags, ent, cmd)
                {
                    self.voted_off = Some(vote);
                }
            }
            "listmaps" => {
                self.rules
                    .list_maps_command(eng, &self.ids, &mut self.players, ent);
            }
            "votemap" => {
                self.rules
                    .vote_map_command(eng, &self.ids, &mut self.players, ent, cmd);
            }
            "timeleft" => {
                let time_limit = self.rules.time_limit;
                client_commands::time_left(eng, &self.ids, &mut self.players, ent, time_limit);
            }
            "listplayers" => {
                player::vote::list_players_command(eng, &self.ids, &mut self.players, ent);
            }
            "client_buy_open" => {
                let Some(player) = self.players.get_mut(&ent) else {
                    return true;
                };
                if matches!(player.menu, player::Menu::Off | player::Menu::Plugin) {
                    player.menu = player::Menu::ClientBuy;
                }
                if player.signals.get_state() & buy::SIGNAL_BUY == 0 {
                    eng.message(MsgDest::One(ent), self.ids.get(player::Msg::BuyClose), &[]);
                }
            }
            "client_buy_close" => {
                if let Some(player) = self.players.get_mut(&ent) {
                    if player.menu == player::Menu::ClientBuy {
                        player.menu = player::Menu::Off;
                    }
                }
            }
            "menuselect" | "cl_setautobuy" | "cl_setrebuy" | "ignorerad" => {
                return self.menu_command(eng, ent, cmd);
            }
            "chooseteam" | "showbriefing" | "become_vip" => {
                return self.join_command(eng, ent, cmd);
            }
            "ignoremsg" => {
                client_commands::ignore_messages(eng, &self.ids, &mut self.players, ent);
            }
            // Only a proxy may ask to watch.
            "spectate"
                if eng
                    .ent(ent)
                    .is_some_and(|v| v.flags & player::FL_PROXY != 0) =>
            {
                self.with_join(ent, |state, actors, ctx| {
                    let players = &mut *actors.players;
                    let rules = &mut *actors.rules;
                    let slot = join::SLOT_SPECT;
                    join::choose_team(
                        state,
                        players,
                        eng,
                        actors.ids,
                        ent,
                        rules,
                        ctx,
                        slot,
                        actors.hooks,
                    );
                });
            }
            "specmode" => self.spec_mode(eng, ent, entvars::atoi(&arg)),
            "spec_set_ad" => {
                if let Some(player) = self.players.get_mut(&ent) {
                    player.observer_auto_director = entvars::atof(&arg) > 0.0;
                }
            }
            "follownext" => self.observer_follow(eng, ent, entvars::atoi(&arg) != 0, None),
            "follow" => self.observer_follow(eng, ent, false, Some(&arg)),
            // The client asks for a version of the movement code. A newer one than the
            // server's is set back, and the client is told.
            "cl_pmove_version" => {
                let player = self.players.get_mut(&ent);
                if let (Some(player), Some(text)) = (player, cmd_arg(cmd, 1)) {
                    let version = MovementVersion::parse(&text);
                    player.movement_version = version.min(MovementVersion::SERVER);
                    if version > MovementVersion::SERVER {
                        let text = MovementVersion::SERVER_TEXT;
                        eng.stuff_cmd(ent, &format!("cl_pmove_version {text}\n"));
                    }
                }
            }
            _ => return self.run_mimicked_command(eng, ent, &name, &arg, cmd),
        }
        true
    }

    /// The commands that the bots run too when they mimic the player. All but the first few are for
    /// the living only.
    fn run_mimicked_command(
        &mut self,
        eng: &mut dyn EngineApi,
        ent: u16,
        name: &str,
        arg: &str,
        cmd: &str,
    ) -> bool {
        if self.state.voice.client_command(eng, ent, name, cmd) {
            return true;
        }
        self.mimic_client_command(eng, ent, cmd);
        match name {
            "mp_debug" => {
                client_commands::debug(eng, &mut self.state.debug_flags, arg);
                return true;
            }
            "jointeam" | "joinclass" => return self.join_command(eng, ent, cmd),
            _ if player::is_dead(eng, ent) => return true,
            "nightvision" => {
                client_commands::night_vision(eng, &self.ids, &mut self.players, ent);
            }
            "drop" => self.drop_command(eng, ent, arg),
            // It does nothing in the original either.
            "fov" => {}
            "use" => self.select_item(eng, ent, arg),
            _ if name.starts_with("weapon_") => self.select_item(eng, ent, name),
            "lastinv" => {
                weapons::select::select_last_item(
                    &mut self.state,
                    &mut self.players,
                    &self.rules,
                    eng,
                    ent,
                    combat_of(&mut self.combat_hooks),
                );
            }
            "give" => {
                let (state, mut actors) = self.split();
                client_commands::give(state, &mut actors, eng, ent, arg);
            }
            _ => return self.menu_command(eng, ent, cmd),
        }
        true
    }

    /// SelectItem for `use NAME` and `weapon_NAME`.
    fn select_item(&mut self, eng: &mut dyn EngineApi, ent: u16, name: &str) {
        let (state, players) = (&mut self.state, &mut self.players);
        weapons::select::select_item(
            state,
            players,
            &self.rules,
            eng,
            ent,
            name,
            combat_of(&mut self.combat_hooks),
        );
    }

    /// `drop`: with a shield, whatever the name, a held C4 is dropped by name and anything else
    /// drops the shield. Without one the item `name` goes.
    fn drop_command(&mut self, eng: &mut dyn EngineApi, ent: u16, mut name: &str) {
        if let Some(player) = self.players.get(&ent).filter(|p| p.has_shield()) {
            let holds_c4 = player
                .active
                .and_then(|item| self.state.weapons.get(item))
                .is_some_and(|row| row.id == weapons::WeaponId::C4);
            if !holds_c4 {
                player::shield::drop_shield(
                    &mut self.state,
                    eng,
                    &self.rules,
                    &mut self.players,
                    ent,
                    true,
                    combat_of(&mut self.combat_hooks),
                );
                return;
            }
            name = "weapon_c4";
        }
        weaponbox::drop_player_item(
            &mut self.state,
            eng,
            &self.ids,
            &mut self.rules,
            &mut self.players,
            ent,
            name,
            combat_of(&mut self.combat_hooks),
        );
    }

    /// Runs `run` with what a join of client `ent` reads.
    fn with_join<T>(
        &mut self,
        ent: u16,
        run: impl FnOnce(&mut GameState, &mut Actors<'_>, &join::JoinCtx) -> T,
    ) -> T {
        let spawns = self.state.spawn_points.clone();
        let name = self.names.get(&ent).cloned().unwrap_or_default();
        let (state, mut actors) = self.split();
        let ctx = join::JoinCtx {
            spawns: &spawns,
            name: &name,
            hooks: actors.hooks,
            skip_menu: false,
        };
        run(state, &mut actors, &ctx)
    }

    /// The team and class commands, join.rs.
    fn join_command(&mut self, eng: &mut dyn EngineApi, ent: u16, cmd: &str) -> bool {
        self.with_join(ent, |state, actors, ctx| {
            let (players, rules) = (&mut *actors.players, &mut *actors.rules);
            join::command(
                state,
                players,
                eng,
                actors.ids,
                ent,
                rules,
                ctx,
                cmd,
                actors.hooks,
            )
        })
    }

    /// The menus, the buy and radio commands, and what is no command.
    fn menu_command(&mut self, eng: &mut dyn EngineApi, ent: u16, cmd: &str) -> bool {
        self.with_join(ent, |state, actors, ctx| {
            let (players, rules) = (&mut *actors.players, &mut *actors.rules);
            buy::commands::command(
                state,
                players,
                rules,
                actors.ids,
                eng,
                ctx,
                ent,
                cmd,
                actors.hooks,
            )
        })
    }

    /// The game additions: EndRoundMessage fires the targets named "game_round_end". The rules ask
    /// for it, and it runs at the end of the engine call that ended the round.
    // EndRoundMessage dispatches winner news.
    fn fire_round_end(&mut self, eng: &mut dyn EngineApi) {
        if !std::mem::take(&mut self.rules.fire_round_end) {
            return;
        }
        self.tell_round_news(eng);
        let mut actors = actors::Actors {
            players: &mut self.players,
            rules: &mut self.rules,
            ids: &self.ids,
            hooks: combat_of(&mut self.combat_hooks),
        };
        fire::fire_targets(
            &mut self.state,
            &mut actors,
            eng,
            "game_round_end",
            None,
            None,
            kind::UseType::Toggle,
        );
    }
}

impl GameDll for Game {
    fn run_action(
        &mut self,
        eng: &mut dyn EngineApi,
        action: &gs_hooks::actions::Action,
    ) -> Result<(), String> {
        actions::run(self, eng, action)
    }

    fn pmove_settings(&mut self, eng: &mut dyn EngineApi, ent: u16) -> PmoveSettings {
        let cv = self.cvars;
        let get = |var| eng.cvar_get_float(CvarRef::Handle(var));
        let player = self.players.get(&ent);
        PmoveSettings {
            flymove_method: get(cv.flymove_method),
            stamina_restore_rate: get(cv.stamina_restore_rate),
            unduck_method: get(cv.unduck_method),
            freezetime_duck: get(cv.freezetime_duck),
            freezetime_jump: get(cv.freezetime_jump),
            jump_height: get(cv.jump_height),
            autobunnyhopping: get(cv.sv_autobunnyhopping),
            enablebunnyhopping: get(cv.sv_enablebunnyhopping),
            longjump_cooldown: get(cv.longjump_cooldown),
            freeze_period: self.rules.freeze_period,
            longjump: player.is_some_and(|p| p.long_jump),
            movement_version: player.map_or_else(MovementVersion::default, |p| p.movement_version),
        }
    }

    fn inconsistent_file(
        &mut self,
        eng: &mut dyn EngineApi,
        _ent: u16,
        filename: &str,
    ) -> Option<String> {
        (eng.cvar_get_float(gs_hooks::surface::CvarRef::Name("mp_consistency")) != 0.0)
            .then(|| format!("Server is enforcing file consistency for {filename}\n"))
    }

    #[allow(clippy::too_many_arguments)]
    fn create_baseline(
        &mut self,
        _eng: &mut dyn EngineApi,
        player: bool,
        eindex: i32,
        ent: &EntVars,
        playermodelindex: i32,
        mins: [f32; 3],
        maxs: [f32; 3],
    ) -> EntityState {
        let mut baseline = EntityState {
            origin: ent.origin,
            angles: ent.angles,
            frame: ent.frame,
            skin: ent.skin as i16,
            // byte(...): an int keeps its low byte; a float is cut to an int first.
            rendermode: i32::from(ent.rendermode as u8),
            renderamt: i32::from(ent.renderamt as i32 as u8),
            rendercolor: ent.rendercolor.map(|v| v as i32 as u8),
            renderfx: i32::from(ent.renderfx as u8),
            ..EntityState::default()
        };
        if player {
            baseline.mins = mins;
            baseline.maxs = maxs;
            baseline.colormap = eindex;
            baseline.modelindex = playermodelindex;
            baseline.friction = 1.0;
            baseline.movetype = 3; // MOVETYPE_WALK
            baseline.solid = i16::from(consts::SOLID_SLIDEBOX);
            baseline.scale = ent.scale;
            baseline.framerate = 1.0;
            baseline.gravity = 1.0;
        } else {
            baseline.mins = ent.mins;
            baseline.maxs = ent.maxs;
            baseline.modelindex = i32::from(ent.modelindex);
            baseline.movetype = i32::from(ent.movetype);
            baseline.scale = ent.scale;
            baseline.solid = i16::from(ent.solid);
            baseline.framerate = ent.framerate;
            baseline.gravity = ent.gravity;
        }
        baseline
    }

    fn client_connect(&mut self, _eng: &mut dyn EngineApi, ent: u16, _name: &str) -> bool {
        self.state.voice.client_connected(ent);
        true
    }

    fn touch(&mut self, eng: &mut dyn EngineApi, touched: u16, other: u16) {
        // A touch is declined when either entity is pending the engine's free pass. GiveNamedItem
        // relies on this after an item's DROP_TO_FLOOR fails.
        if eng
            .ent(touched)
            .is_some_and(|v| v.flags & consts::FL_KILLME != 0)
            || eng
                .ent(other)
                .is_some_and(|v| v.flags & consts::FL_KILLME != 0)
        {
            return;
        }
        let mut actors = actors::Actors {
            players: &mut self.players,
            rules: &mut self.rules,
            ids: &self.ids,
            hooks: combat_of(&mut self.combat_hooks),
        };
        touch_entity(&mut self.state, &mut actors, eng, touched, other);
        bots::body::touch(&mut self.state, &mut actors, eng, touched, other);
        if let Some(Kind::Weapon | Kind::CyclerWeapon) = self.state.kind(touched) {
            weapons::base::default_touch(&mut self.state, &mut actors, eng, touched, other);
        }
        self.fire_round_end(eng);
    }

    fn blocked(&mut self, eng: &mut dyn EngineApi, pusher: u16, other: u16) {
        let mut actors = actors::Actors {
            players: &mut self.players,
            rules: &mut self.rules,
            ids: &self.ids,
            hooks: combat_of(&mut self.combat_hooks),
        };
        blocked_entity(&mut self.state, &mut actors, eng, pusher, other);
        self.fire_round_end(eng);
    }

    fn client_command(&mut self, eng: &mut dyn EngineApi, ent: u16, cmd: &str) -> bool {
        // Is the client spawned yet?
        if !self.players.contains_key(&ent) {
            return false;
        }
        let handled = self.run_client_command(eng, ent, cmd);
        self.fire_round_end(eng);
        handled
    }

    fn client_disconnect(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        // Most of it is behind `!IsGameOver`, so a client that leaves during the intermission gets
        // no notice, no messages and no log line, and its entity is left as it is. Tinyhlds's own
        // tables drop it anyway.
        let is_bot = self.players.get(&ent).is_some_and(|p| p.bot.is_some());
        if let Some(player) = self.players.get(&ent) {
            let left = if is_bot {
                Left {
                    team: None,
                    team_index: 0,
                    model: player::ModelName::Unassigned,
                }
            } else {
                Left {
                    team: player.team,
                    team_index: player.team_index(),
                    model: player.model,
                }
            };
            self.left.insert(ent, left);
        }
        if !self.rules.is_game_over() {
            self.client_disconnect_in_game(eng, ent);
        }
        if is_bot {
            bots::voice::bot_left(eng, &self.ids, ent);
        }
        self.players.remove(&ent);
        self.state.bots.forget(ent);
        // CCSBotManager::OnFreeEntPrivateData, which `Bot::forget` is. The original frees the data
        // when the next client takes the slot.
        let hooks = combat_of(&mut self.combat_hooks);
        for (&other, player) in self.players.iter_mut() {
            if crate::questions::asked_bot(hooks, eng, other, player) {
                if let Some(bot) = player.bot.as_mut() {
                    bot.forget(ent);
                }
            }
        }
        self.names.remove(&ent);
        self.vgui_menus.remove(&ent);
        self.show_hints.remove(&ent);
        self.auto_wep_switch.remove(&ent);
        if let Some(vote) = self.voted_off.take_if(|vote| vote.ent == ent) {
            vote.count_is_done(eng, &self.ids, &mut self.players);
        }
        self.fire_round_end(eng);
    }

    fn client_user_info_changed(
        &mut self,
        eng: &mut dyn EngineApi,
        ent: u16,
        info: &str,
    ) -> Option<String> {
        let buffer_name = info_value(info, "name");
        let mut final_name = buffer_name.to_string();
        // ClientUserInfoChanged: a player whose name is set and differs from the userinfo's asks
        // for the new one, cut to 31 bytes, `%` and `&` made spaces and a leading `#` a `*`. A
        // refused name puts the old one back in the userinfo.
        if let Some(player) = self.players.get_mut(&ent) {
            if !player.netname.is_empty() && player.netname != buffer_name {
                // `char szName[32]` takes the first 31 bytes.
                let mut name: String = chat::cut(&buffer_name, 31)
                    .chars()
                    .map(|c| if c == '%' || c == '&' { ' ' } else { c })
                    .collect();
                if name.starts_with('#') {
                    name.replace_range(..1, "*");
                }
                final_name = if player::set_client_user_info_name(
                    eng,
                    &self.ids,
                    ent,
                    player,
                    &name,
                    combat_of(&mut self.combat_hooks),
                ) {
                    name
                } else {
                    eng.set_client_key_value(ent, "name", &player.netname);
                    player.netname.clone()
                };
            }
            // pev->netname points at cl->name (SV_Spawn_f), which takes the userinfo's name after
            // every ClientUserInfoChanged, the first name of an unnamed player included.
            player.netname = final_name.clone();
        }
        self.names.insert(ent, final_name);
        // SetPlayerModel, which sets the userinfo's model straight away through
        // SetClientUserInfoModel. The engine call is made here, and this returns None, so the
        // caller keeps the userinfo it has. An edict that never had a player has nothing to set.
        // One whose player left still has that player, so a newcomer starts with its team and
        // model.
        let player = self.players.get(&ent).map(|p| (p.team, p.model));
        let Some((team, model)) = player.or_else(|| self.left.get(&ent).map(|l| (l.team, l.model)))
        else {
            self.set_prefs_from_userinfo(ent, info);
            return None;
        };
        // The chain is out of the table while the call borrows the game.
        let chain =
            std::mem::take(&mut combat_of(&mut self.combat_hooks).rules_client_user_info_changed);
        chain.dispatch(&mut (), eng, ent, info, |_, eng, ent, info| {
            let current = info_value(info, "model");
            player::death::set_player_model(
                eng,
                ent,
                &current,
                team,
                model,
                combat_of(&mut self.combat_hooks),
            );
            self.set_prefs_from_userinfo(ent, info);
        });
        combat_of(&mut self.combat_hooks).rules_client_user_info_changed = chain;
        None
    }

    fn client_put_in_server(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        self.put_client_in_server(eng, ent, None);
    }

    /// Tinyhlds has no classname hash, so the original's RemoveEntityHashValue has no counterpart
    /// here.
    fn release_entity_private_data(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        let (state, players) = (&mut self.state, &mut self.players);
        weapons::inventory::leave_owner(
            state,
            eng,
            &self.rules,
            players,
            ent,
            combat_of(&mut self.combat_hooks),
        );
        point_command::on_destroy(state, eng, ent);
        fire::update_on_remove(state, eng, ent);
        self.players.remove(&ent);
        self.state.forget(ent);
        // An entity that is freed before its Spawn still has its keys.
        self.keys.remove(&ent);
    }

    fn client_data(&mut self, eng: &mut dyn EngineApi, ent: u16, send_weapons: bool) -> ClientData {
        player::client_data(
            eng,
            ent,
            &self.players,
            &self.rules,
            &self.state.weapons,
            send_weapons,
        )
    }

    /// (CLIENT_WEAPONS). The slots are zeroed, and a client with no player still gets the zeroed
    /// set (its `!pPlayer` return is 1).
    fn get_weapon_data(&mut self, _eng: &mut dyn EngineApi, ent: u16) -> Option<WeaponDataSet> {
        Some(weapons::base::weapon_data(
            &self.state,
            self.players.get(&ent),
        ))
    }

    /// the player stores the usercmd's random seed.
    fn cmd_start(&mut self, eng: &mut dyn EngineApi, ent: u16, seed: u32) {
        if let Some(p) = self.players.get_mut(&ent) {
            if let Some(v) = eng.ent(ent).filter(|v| v.groupinfo != 0) {
                let mask = v.groupinfo;
                eng.set_group_mask(mask, consts::GROUP_OP_AND);
            }
            p.random_seed = seed;
        }
    }

    /// a ducking player's hull is the duck hull.
    fn cmd_end(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        if !self.players.contains_key(&ent) {
            return;
        }
        if eng.ent(ent).is_some_and(|v| v.groupinfo != 0) {
            eng.set_group_mask(0, consts::GROUP_OP_AND);
        }
        if eng
            .ent(ent)
            .is_some_and(|v| v.flags & (gs_pm::FL_DUCKING as u32) != 0)
        {
            eng.set_size(ent, consts::VEC_DUCK_HULL_MIN, consts::VEC_DUCK_HULL_MAX);
        }
    }

    fn think(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        if let Some(v) = eng.ent(ent).filter(|v| v.flags & FL_DORMANT != 0) {
            let text = format!("Dormant entity {} is thinking!!\n", v.classname);
            eng.alert_message(AlertType::Error, &text.raw());
        }
        self.think_entity(eng, ent);
        self.fire_round_end(eng);
    }
    /// The rules Think, the game-over return and CLocalNav Think are below; bot work and EndFrame
    /// run from next_player_move. `gpGlobals->teamplay` is 1 where a script reads it,
    /// `g_iSkillLevel` is only read by the autoaim, which is always zero, and TheTutor is null on
    /// a dedicated server.
    fn start_frame(&mut self, eng: &mut dyn EngineApi) {
        self.frame_active = false;
        self.rules.think(
            eng,
            &self.ids,
            &mut self.players,
            &mut self.state,
            &self.left,
            combat_of(&mut self.combat_hooks),
        );
        self.fire_round_end(eng);
        // StartFrame returns during the intermission, before CLocalNav::Think.
        if self.rules.is_game_over() {
            return;
        }
        self.state.nav_queue.think(&mut self.state.hostages, eng);
        self.frame_active = true;
    }

    /// `TheBots->StartFrame()` of StartFrame, which the rules end during the intermission.
    /// When the last bot has yielded its command, this is the tail of StartFrame, after the bot
    /// work and before server physics.
    fn next_player_move(&mut self, eng: &mut dyn EngineApi) -> Option<PlayerCmd> {
        if !self.frame_active {
            return None;
        }
        let command = self.bot_frame(eng);
        if command.is_none() {
            trigger_setorigin::end_frame(&mut self.state, eng);
            self.frame_active = false;
        }
        command
    }

    /// The hostages and the weapon data need nothing here: the next map starts with a new game.
    /// Host_ClearMemory then frees every entity. Point commands queue their cvar resets here, but
    /// retain their rows until the load succeeds so a failed load can resume the old map; global
    /// names still end with their entity.
    fn server_deactivate(&mut self, eng: &mut dyn EngineApi) {
        // CHalfLifeMultiplay::ServerDeactivate is for career games only: the chain is
        // for plugins.
        combat_of(&mut self.combat_hooks)
            .rules_server_deactivate
            .dispatch(&mut (), eng, |_, _| {});
        let edict_count = (0..)
            .take_while(|&ent| eng.ent_or_stale(ent).is_some())
            .count() as u16;
        for ent in 0..edict_count {
            point_command::on_deactivate(&mut self.state, eng, ent);
            fire::update_on_remove(&mut self.state, eng, ent);
        }
        self.state.bots.server_deactivate();
        self.state.nav_queue.reset();
    }
    /// See `player::think::pre_think`.
    fn player_pre_think(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        // The name the team pick of humans_join_team reads (JoinCtx).
        let name = self.names.get(&ent).map_or("", String::as_str);
        let mut actors = actors::Actors {
            players: &mut self.players,
            rules: &mut self.rules,
            ids: &self.ids,
            hooks: combat_of(&mut self.combat_hooks),
        };
        player::think::pre_think(&mut self.state, &mut actors, eng, ent, name);
        self.fire_round_end(eng);
    }

    /// PostThink's weapon step. See `player::think::post_think`.
    fn player_post_think(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        let mut actors = actors::Actors {
            players: &mut self.players,
            rules: &mut self.rules,
            ids: &self.ids,
            hooks: combat_of(&mut self.combat_hooks),
        };
        player::think::post_think(&mut self.state, &mut actors, eng, ent);
        self.fire_round_end(eng);
    }

    /// A kill within a second of the last one does nothing (m_fNextSuicideTime). Otherwise the
    /// player kills itself (CBasePlayer::Kill, combat::killed::kill).
    fn client_kill(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        let Some(player) = self.players.get_mut(&ent) else {
            return;
        };
        if player.next_suicide_time > eng.time() {
            return;
        }
        player.next_suicide_time = eng.time() + 1.0;
        let mut actors = actors::Actors {
            players: &mut self.players,
            rules: &mut self.rules,
            ids: &self.ids,
            hooks: combat_of(&mut self.combat_hooks),
        };
        combat::killed::kill(&mut self.state, &mut actors, eng, ent);
        self.fire_round_end(eng);
    }

    fn player_customization(&mut self, eng: &mut dyn EngineApi, ent: u16, kind: i32, frames: i32) {
        // resourcetype_t.
        const T_DECAL: i32 = 3;
        let problem = match (self.players.get_mut(&ent), kind) {
            (None, _) => "Couldn't get player",
            (Some(player), T_DECAL) => {
                let shown = (1..8).contains(&frames);
                player.custom_spray_frames = if shown { frames } else { -1 };
                return;
            }
            // A sound, a skin and a model.
            (_, 0..=2) => return,
            _ => "Unknown customization type",
        };
        let text = format!("PlayerCustomization:  {problem}!\n");
        eng.alert_message(AlertType::Console, &text.raw());
    }

    fn key_value(&mut self, eng: &mut dyn EngineApi, ent: u16, key: &str, value: &str) {
        // ED_ParseEdict frees an entity of an unknown class before its spawnflags count, so the
        // engine must not see them.
        if key == "spawnflags" && factory::is_unknown(self.keys.get(&ent).map_or(&[], |keys| keys))
        {
            return;
        }
        // EntvarsKeyvalue comes first. A handled key must never reach the class: CPushable's
        // `size`, for example, is the entvars vector rather than its dead KeyValue branch.
        if !entvars::apply(eng, ent, key, value) {
            factory::key_value(eng, ent, key, value);
        }
        self.keys
            .entry(ent)
            .or_default()
            .push((key.to_string(), value.to_string()));
    }

    fn spawn(&mut self, eng: &mut dyn EngineApi, ent: u16) -> bool {
        let keys = self.keys.remove(&ent).unwrap_or_default();
        // worldspawn makes the rules, and the entity factory sees only the game state.
        let hooks = combat_of(&mut self.combat_hooks);
        std::mem::swap(
            self.state
                .install_rules_chain
                .get_mut()
                .unwrap_or_else(|e| e.into_inner()),
            &mut hooks.install_game_rules,
        );
        let spawned = factory::spawn(hooks, &mut self.state, eng, ent, &keys);
        std::mem::swap(
            self.state
                .install_rules_chain
                .get_mut()
                .unwrap_or_else(|e| e.into_inner()),
            &mut hooks.install_game_rules,
        );
        // Spawn has set the box of an item; SetObjectCollisionBox is asked about it here, where
        // the hooks are.
        if matches!(
            self.state.kind(ent),
            Some(Kind::Weapon | Kind::CyclerWeapon | Kind::Armoury | Kind::WeaponBox)
        ) {
            questions::object_collision_box(hooks, eng, ent, |_, _| {});
        }
        spawned
    }

    fn game_init(&mut self, eng: &mut dyn EngineApi) {
        (self.cvars, self.state.bots.cvars) = multiplay::game_init(eng);
        self.state.cvars = Some(self.cvars);
    }

    fn console_command(&mut self, eng: &mut dyn EngineApi, args: &[&str]) -> bool {
        let handled = self.bot_command(eng, args)
            || multiplay::console_command(
                eng,
                &self.ids,
                &mut self.rules,
                &mut self.state,
                &mut self.players,
                args,
                combat_of(&mut self.combat_hooks),
            );
        self.fire_round_end(eng);
        handled
    }

    fn server_activate(&mut self, eng: &mut dyn EngineApi, max_clients: u8) {
        self.max_clients = max_clients;
        eng.set_serverinfo("pmove", MovementVersion::SERVER_TEXT);
        beam::server_activate(&mut self.state, eng);
        ambient::reset_client_rooms(&mut self.state, max_clients);
        self.ids = player::usermsg::link(eng);
        self.state.message_ids = self.ids;
        // WriteSigonMessages: one WeaponList per registered weapon.
        weapons::write_weapon_list(eng, &self.ids, &self.state.registry);
        self.state.hud_text_pro = self.ids.get(Msg::HudTextPro);
        self.state.screen_shake = self.ids.get(Msg::ScreenShake);
        self.state.screen_fade = self.ids.get(Msg::ScreenFade);
        let rules = self.state.new_rules.take().map_or_else(
            || {
                let mut rules = multiplay::Rules::new(eng, self.cvars);
                rules.read_win_difference(eng);
                rules
            },
            |rules| *rules,
        );
        let previous = std::mem::replace(&mut self.rules, rules);
        self.rules.keep_camera_values_of(&previous);
        // CheckMapConditions of ServerActivate, before the one of the rules' own ServerActivate.
        let hooks = combat_of(&mut self.combat_hooks);
        self.rules.check_map_conditions(eng, hooks);
        // The links between path_tracks need every entity spawned (CPathTrack::Activate).
        let hooks = combat_of(&mut self.combat_hooks);
        for ent in self.state.kept() {
            let state = &mut self.state;
            questions::activate(hooks, eng, ent, |eng, ent| match state.kind(ent) {
                Some(Kind::PathTrack) => pathtrack::activate(state, eng, ent),
                _ => functrain::activate(hooks, state, eng, ent),
            });
        }
        tank::server_activate(&mut self.state, eng);
        let freeze_time = eng.cvar_get_float(CvarRef::Handle(self.cvars.freezetime));
        self.state.bots.server_activate(eng, freeze_time);
        self.state.take_random_spawns();
        if eng.cvar_get_float(CvarRef::Handle(self.cvars.hostage_ai_enable)) != 0.0 {
            self.state.hostage_chatter.load(eng);
            self.state.bots.load_map_for_hostages(eng);
        }
        // The rules' own ServerActivate comes after the bots and the hostages: what they print
        // is before what it sets.
        let hooks = combat_of(&mut self.combat_hooks);
        self.rules.activate(eng, hooks);
        self.rules.bot_round_start = self.state.bots.round_start_timestamp;
        if !self.state.unknown.is_empty() {
            let list: Vec<String> = self
                .state
                .unknown
                .iter()
                .map(|(name, n)| format!("{name} x{n}"))
                .collect();
            eprintln!(
                "gs-cstrike: {} unknown classnames freed: {}",
                self.state.unknown.len(),
                list.join(", ")
            );
        }
    }

    fn setup_visibility(
        &mut self,
        eng: &mut dyn EngineApi,
        view: u16,
        client: u16,
    ) -> Option<[f32; 3]> {
        fullpack::setup_visibility(&self.players, eng, view, client)
    }
}

impl Game {
    /// An absent or empty key is 1. A player who is already in the game has the new value at
    /// once.
    fn set_prefs_from_userinfo(&mut self, ent: u16, info: &str) {
        let pref = |key| match &*info_value(info, key) {
            "" => 1,
            v => entvars::atoi(v),
        };
        let auto_switch = pref("_cl_autowepswitch");
        let vgui = pref("_vgui_menus") != 0;
        let hints = pref("_ah") != 0;
        self.auto_wep_switch.insert(ent, auto_switch);
        self.vgui_menus.insert(ent, vgui);
        self.show_hints.insert(ent, hints);
        if let Some(player) = self.players.get_mut(&ent) {
            player.auto_wep_switch = auto_switch;
            player.vgui_menus = vgui;
            player.show_hints = hints;
        }
    }

    /// ClientPutInServer, for a human or for a new `bot`.
    fn put_client_in_server(
        &mut self,
        eng: &mut dyn EngineApi,
        ent: u16,
        bot: Option<Box<bots::Bot>>,
    ) {
        let name = self.names.get(&ent).cloned().unwrap_or_default();
        let is_bot = bot.is_some();
        let training = !self.rules.is_deathmatch();
        // ClientPutInServer's training branch calls only Spawn and returns. In particular it does
        // not first make a no-team spectator, fire a spawn target, or send the multiplayer
        // scoreboard and observer messages.
        if training {
            let player = Player {
                netname: name,
                vgui_menus: self.vgui_menus.get(&ent).copied().unwrap_or(true),
                show_hints: self.show_hints.get(&ent).copied().unwrap_or(true),
                auto_wep_switch: self.auto_wep_switch.get(&ent).copied().unwrap_or(1),
                bot,
                ..Player::default()
            };
            self.left.remove(&ent);
            self.players.insert(ent, player);
            let (state, actors) = self.split();
            player::spawn::spawn(
                eng,
                actors.ids,
                ent,
                actors.players,
                state,
                actors.rules,
                actors.hooks,
            );
            return;
        }
        let mut player = Player::put_in_server(
            eng,
            ent,
            &mut self.state,
            &mut actors::Actors {
                players: &mut self.players,
                rules: &mut self.rules,
                ids: &self.ids,
                hooks: combat_of(&mut self.combat_hooks),
            },
            &name,
            is_bot,
        );
        player.vgui_menus = self.vgui_menus.get(&ent).copied().unwrap_or(true);
        player.show_hints = self.show_hints.get(&ent).copied().unwrap_or(true);
        player.auto_wep_switch = self.auto_wep_switch.get(&ent).copied().unwrap_or(1);
        player.bot = bot;
        self.left.remove(&ent);
        self.players.insert(ent, player);
        // CCSBot::Spawn runs inside the Spawn of ClientPutInServer, so its draws come before the
        // `#Game_connected` text at the end.
        if is_bot {
            let (state, mut actors) = self.split();
            bots::body::spawn(state, &mut actors, eng, ent);
        }
        player::money::check_start_money(eng);
        // OnConnect
        if let Some(player) = self.players.get_mut(&ent) {
            let start = player::money::start_money(eng);
            player::money::add_account(
                player,
                eng,
                &self.ids,
                ent,
                start,
                player::money::RewardType::PlayerJoin,
                false,
                combat_of(&mut self.combat_hooks),
            );
            player.kill_stats.reset_all();
            player.kill_stats.user_id = eng.player_userid(ent);
        }
        player::hud::connected_text(eng, &self.ids, &name);
    }

    /// The game state and the players, rules, ids and damage chains borrowed apart, so an
    /// engine callback builds its Actors once and every fire in it reaches each Use's players.
    pub(crate) fn split(&mut self) -> (&mut GameState, actors::Actors<'_>) {
        (
            &mut self.state,
            actors::Actors {
                players: &mut self.players,
                rules: &mut self.rules,
                ids: &self.ids,
                hooks: combat_of(&mut self.combat_hooks),
            },
        )
    }

    /// The think of `ent`, by its class.
    fn think_entity(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        let (state, mut actors) = self.split();
        let actors = &mut actors;
        // A killed player's think is PlayerDeathThink, set by Killed. A bot's Think is empty: its
        // death think runs from PreThink alone.
        if let Some((death_think, bot)) = actors
            .players
            .get(&ent)
            .map(|p| (p.death_think, p.bot.is_some()))
        {
            if death_think && !bot {
                player::death::player_death_think(state, actors, eng, ent);
            }
            if death_think || bot {
                return;
            }
        }
        if state.removing.contains(&ent) {
            fire::sub_remove(state, eng, ent);
            return;
        }
        // A toggle's think is on its row (toggle.rs), so it runs before the class match.
        toggle::think(state, actors, eng, ent);
        movers::think(state, actors, eng, ent);
        match state.kind(ent) {
            Some(Kind::InfoDecal { targeted }) => {
                decal::info_decal_think(state, eng, ent, targeted);
            }
            Some(Kind::Armoury) => airbox::airbox_think(state, eng, ent),
            Some(Kind::Breakable) => breakable::breakable_think(state, actors, eng, ent),
            Some(Kind::EnvSprite) => sprite::env_sprite_think(state, eng, ent),
            Some(Kind::EnvGlow) => sprite::env_glow_think(state, eng, ent),
            Some(Kind::CyclerSprite) => sprite::cycler_sprite_think(state, eng, ent),
            Some(Kind::DelayedUse) => fire::delayed_use_think(state, actors, eng, ent),
            Some(Kind::AutoTrigger) => trigger::auto_think(state, actors, eng, ent),
            Some(Kind::TriggerRandom) => {
                trigger_random::trigger_random_think(state, actors, eng, ent);
            }
            Some(Kind::MultiManager) => trigger::multi_manager_think(state, actors, eng, ent),
            Some(Kind::MultiSource) => trigger::multisource_think(actors.hooks, state, eng, ent),
            Some(Kind::TriggerHurt) => trigger::radiation_think(state, actors, eng, ent),
            Some(Kind::TriggerMultiple | Kind::TriggerCounter) => {
                trigger::multi_trigger_think(state, eng, ent);
            }
            Some(Kind::TriggerMonsterJump { .. }) => trigger_misc::monsterjump_think(eng, ent),
            Some(Kind::FireAndDie) => {
                trigger_misc::fireanddie_think(state, actors, eng, ent);
            }
            Some(Kind::TargetCdAudio) => {
                trigger_misc::target_cdaudio_think(state, eng, ent);
            }
            Some(Kind::TriggerCamera) => {
                trigger_misc::trigger_camera_think(state, actors, eng, ent);
            }
            Some(Kind::AmbientGeneric) => {
                crate::ambient::ambient_think(state, eng, ent);
            }
            Some(Kind::EnvSound) => crate::ambient::env_sound_think(state, eng, ent),
            Some(Kind::EnvSpark | Kind::EnvDebris) => spark::env_spark_think(state, eng, ent),
            Some(Kind::MomentaryRotButton) => {
                buttons::momentary_rot_button_think(state, actors, eng, ent)
            }
            Some(Kind::GenericCycler) => cycler::cycler_think(state, eng, ent),
            Some(Kind::CyclerWreckage) => cycler::cycler_wreckage_think(state, eng, ent),
            Some(Kind::Speaker) => small_ents::speaker_think(state, eng, ent),
            Some(Kind::MonsterMortar) => small_ents::monster_mortar_think(state, actors, eng, ent),
            Some(Kind::PlayerLoadSaved) => {
                small_ents::player_loadsaved_think(actors.hooks, state, eng, ent)
            }
            Some(Kind::FuncGrenCatch) => small_ents::func_grencatch_think(state, actors, eng, ent),
            Some(Kind::EnvBeam) => {
                beam::beam_think(state, actors, eng, ent);
            }
            Some(Kind::GibShooter | Kind::EnvShooter) => {
                shooter::shooter_think(actors.hooks, state, eng, ent);
            }
            Some(Kind::Gib) => gib::gib_think(actors.hooks, state, eng, ent),
            Some(Kind::Grenade) => {
                grenade::grenade_think(state, actors, eng, ent);
            }
            Some(Kind::EnvLaser) => laser::env_laser_think(state, actors, eng, ent),
            Some(Kind::FuncTank) => tank::tank_think(state, actors, eng, ent),
            Some(Kind::FuncTankControls) => tank::controls_think(state, eng, ent),
            Some(Kind::EnvBubbles) => effects::env_bubbles_think(state, eng, ent),
            Some(Kind::EnvBombGlow) => effects::env_bombglow_think(state, eng, ent),
            Some(Kind::TestEffect) => effects::test_effect_think(state, eng, ent),
            Some(Kind::EnvFunnel) => effects::env_funnel_think(state, eng, ent),
            // Only CWorld's chapter-title message gets SUB_CallUseToggle.
            Some(Kind::EnvMessage) if state.is_chapter_message(ent) => {
                effects::env_message_use(state, actors, eng, ent, Some(ent))
            }
            Some(Kind::ItemSodacan) => effects::item_sodacan_think(state, eng, ent),
            Some(Kind::InfoIntermission) => effects::info_intermission_think(eng, ent),
            Some(Kind::SparkShower) => effects::spark_shower_think(state, eng, ent),
            Some(Kind::EnvExplosion) => explode::explosion_smoke(state, eng, ent),
            Some(Kind::FuncTrackTrain) => tracktrain::think(state, actors, eng, ent),
            Some(Kind::FuncTrainControls) => tracktrain::train_controls_find(state, eng, ent),
            Some(Kind::FuncVehicle) => vehicle::think(actors.hooks, state, eng, ent),
            Some(Kind::FuncVehicleControls) => vehicle::vehicle_controls_find(state, eng, ent),
            Some(Kind::Weapon) => weapons::base::think(state, actors.rules, eng, ent),
            Some(Kind::WeaponBox) => {
                weaponbox::think(state, eng, actors.ids, actors.players, actors.hooks, ent)
            }
            Some(Kind::WeaponShield) => shield::think(state, eng, ent),
            Some(Kind::Item) => items::materialize(state, actors.rules, eng, ent),
            Some(Kind::Ammo) => ammo_entity::think(state, actors.rules, eng, ent),
            Some(Kind::FuncHealthCharger | Kind::FuncRecharge) => {
                chargers::think(state, eng, ent);
            }
            Some(Kind::ItemAirtank) => airtank::think(state, actors, eng, ent),
            // CDeadHEV's think is SUB_Remove, unless a no-gibs corpse is fading.
            Some(Kind::MonsterHevSuitDead) => player_ents::dead_hev_suit_think(state, eng, ent),
            Some(Kind::SprayCan) => {
                player::impulse::spray_can_think(actors.hooks, state, actors.players, eng, ent);
            }
            Some(Kind::BloodSplat) => {
                player::impulse::blood_splat_spray(actors.hooks, state, eng, ent)
            }
            Some(Kind::Hostage) => {
                hostage::think(state, actors, eng, ent);
            }
            _ => {}
        }
    }
}

impl Game {
    /// The observer loop. Each player, in slot order and skipping the dormant ones, that watches
    /// the player in slot `gone` leaves observer mode and enters its mode again (Observer_SetMode),
    /// which finds it the next target or leaves it roaming. An observer that searched a moment ago
    /// searches again.
    fn retarget_observers_of(&mut self, eng: &mut dyn EngineApi, gone: u16) {
        let slots: Vec<u16> = self.players.keys().copied().collect();
        for observer in slots {
            if eng
                .ent(observer)
                .is_none_or(|v| v.flags & FL_DORMANT == FL_DORMANT)
            {
                continue;
            }
            if self.players.get(&observer).and_then(|p| p.observer_target) != Some(gone) {
                continue;
            }
            let Some(v) = eng.ent_mut(observer) else {
                continue;
            };
            let mode = v.iuser1;
            v.iuser1 = player::OBS_NONE;
            if let Some(player) = self.players.get_mut(&observer) {
                player.next_follow_time = 0.0;
            }
            observer::set_mode(
                &mut self.players,
                eng,
                &self.ids,
                observer,
                mode,
                combat_of(&mut self.combat_hooks),
            );
        }
    }

    /// The `specmode` command. An observer that may switch modes is moved to the mode
    /// (Observer_SetMode); otherwise the mode is only kept as m_iObserverLastMode. ADStop is sent
    /// for OBS_CHASE_FREE.
    fn spec_mode(&mut self, eng: &mut dyn EngineApi, ent: u16, mode: i32) {
        if self.may_switch_observer_modes(eng, ent) {
            observer::set_mode(
                &mut self.players,
                eng,
                &self.ids,
                ent,
                mode,
                combat_of(&mut self.combat_hooks),
            );
        } else {
            self.players.entry(ent).or_default().observer_last_mode = mode;
        }
        if mode == OBS_CHASE_FREE {
            eng.message(MsgDest::One(ent), self.ids.get(Msg::ADStop), &[]);
        }
    }

    /// The `follownext` and `follow` commands. `follow` passes its name argument (and never
    /// reverses); `follownext` passes `reverse` (its argument is non-zero) and no name. Only an
    /// observer that may switch modes searches (Observer_FindNextPlayer).
    fn observer_follow(
        &mut self,
        eng: &mut dyn EngineApi,
        ent: u16,
        reverse: bool,
        name: Option<&str>,
    ) {
        if !self.may_switch_observer_modes(eng, ent) {
            return;
        }
        let names = name.map(|n| (n, &self.names));
        observer::find_next_player(
            &mut self.players,
            eng,
            &self.ids,
            ent,
            reverse,
            names,
            combat_of(&mut self.combat_hooks),
        );
    }

    /// `GetObserverMode != OBS_NONE && CanSwitchObserverModes`, the test of specmode and the follow
    /// commands.
    fn may_switch_observer_modes(&self, eng: &dyn EngineApi, ent: u16) -> bool {
        let observing = eng.ent(ent).map_or(OBS_NONE, |v| v.iuser1) != OBS_NONE;
        observing
            && self
                .players
                .get(&ent)
                .is_some_and(|p| p.can_switch_observer_modes)
    }
}

/// The Touch of each class, by `Kind`, for the entity `touched` that has it.
fn touch_entity(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    touched: u16,
    other: u16,
) {
    if let Some(Kind::FuncBuyzone) = state.kind(touched) {
        let zone_team = state.zones.get(&touched).map_or(0, |z| z.team);
        buy::buy_touch(actors, eng, state.map_buying(), zone_team, other);
    }
    if let Some(Kind::FuncDoor | Kind::FuncWater | Kind::FuncDoorRotating) = state.kind(touched) {
        doors::door_touch(state, actors, eng, touched, other);
    }
    if let Some(Kind::FuncButton | Kind::FuncRotButton) = state.kind(touched) {
        buttons::button_touch(state, actors, eng, touched, other);
    }
    if let Some(Kind::FuncRotating) = state.kind(touched) {
        movers::rotating_touch(state, actors, eng, touched, other);
    }
    if let Some(Kind::FuncPendulum) = state.kind(touched) {
        movers::pendulum_touch(state, actors, eng, touched, other);
    }
    if let Some(Kind::TriggerMultiple) = state.kind(touched) {
        trigger::multi_touch(state, actors, eng, touched, other);
    }
    if let Some(Kind::TriggerHurt) = state.kind(touched) {
        trigger::hurt_touch(state, actors, eng, touched, other);
    }
    match state.kind(touched) {
        Some(Kind::TriggerPush) => trigger_misc::push_touch(state, eng, touched, other),
        Some(Kind::TriggerTeleport) => {
            trigger_misc::teleport_touch(actors.hooks, state, actors.players, eng, touched, other);
        }
        Some(Kind::TriggerGravity) => {
            trigger_misc::gravity_touch(eng, actors.hooks, touched, other)
        }
        Some(Kind::FuncFriction) => trigger_misc::friction_touch(state, eng, touched, other),
        Some(Kind::TriggerMonsterJump { .. }) => {
            trigger_misc::monsterjump_touch(eng, touched, other);
        }
        Some(Kind::TriggerCdAudio) => {
            trigger_misc::cdaudio_touch(state, eng, actors.hooks, touched, other)
        }
        Some(Kind::TriggerAutosave) => {
            trigger_misc::autosave_touch(state, actors, eng, touched, other);
        }
        Some(Kind::TriggerEndSection { touch: true, .. }) => {
            trigger_misc::endsection_touch(
                actors.hooks,
                state,
                actors.players,
                eng,
                touched,
                other,
            );
        }
        Some(Kind::TriggerChangeLevel) => {
            changelevel::changelevel_touch(state, actors, eng, touched, other);
        }
        _ => {}
    }
    if let Some(Kind::Breakable) = state.kind(touched) {
        breakable::break_touch(state, actors, eng, touched, other);
    }
    if let Some(Kind::FuncPushable) = state.kind(touched) {
        pushable::pushable_touch(state, eng, actors.hooks, touched, other);
    }
    if let Some(Kind::Grenade) = state.kind(touched) {
        grenade::bounce_touch(state, eng, touched, other);
    }
    if let Some(Kind::Gib) = state.kind(touched) {
        gib::bounce_gib_touch(actors.hooks, state, eng, touched, other);
    }
    if let Some(Kind::ItemSodacan) = state.kind(touched) {
        effects::item_sodacan_touch(state, actors, eng, touched, other);
    }
    if let Some(Kind::SparkShower) = state.kind(touched) {
        effects::spark_shower_touch(eng, touched);
    }
    if let Some(Kind::FuncBombTarget) = state.kind(touched) {
        brush::bomb_target_touch(state, actors, eng, touched, other);
    }
    if let Some(Kind::FuncVipSafetyzone) = state.kind(touched) {
        brush::vip_safety_touch(state, actors, eng, other);
    }
    if let Some(Kind::FuncEscapezone) = state.kind(touched) {
        brush::escape_touch(actors, eng, other);
    }
    if let Some(Kind::WeaponShield) = state.kind(touched) {
        shield::touch(
            state,
            eng,
            actors.ids,
            actors.rules,
            actors.players,
            touched,
            other,
            actors.hooks,
        );
    }
    if let Some(Kind::PlatTrigger) = state.kind(touched) {
        plats::plat_trigger_touch(state, actors, eng, touched, other);
    }
    if let Some(Kind::Item) = state.kind(touched) {
        items::item_touch(state, actors, eng, touched, other);
    }
    if let Some(Kind::Ammo) = state.kind(touched) {
        ammo_entity::ammo_touch(
            state,
            eng,
            actors.ids,
            actors.players,
            touched,
            other,
            actors.hooks,
        );
    }
    if let Some(Kind::ItemAirtank) = state.kind(touched) {
        airtank::touch(state, actors, eng, touched, other);
    }
    if let Some(Kind::Hostage) = state.kind(touched) {
        hostage::touch(state, actors, eng, touched, other);
    }
    if let Some(Kind::FuncGrenCatch) = state.kind(touched) {
        small_ents::func_grencatch_touch(state, eng, touched);
    }
    if let Some(Kind::FuncWeaponCheck) = state.kind(touched) {
        small_ents::func_weaponcheck_touch(state, actors, eng, touched, other);
    }
    if let Some(Kind::FuncHostageRescue) = state.kind(touched) {
        hostage::rescue_zone_touch(state, actors.players, eng, actors.hooks, other);
    }
    if let Some(Kind::WeaponBox) = state.kind(touched) {
        weaponbox::touch(
            state,
            eng,
            actors.ids,
            actors.rules,
            actors.players,
            touched,
            other,
            actors.hooks,
        );
    }
    if let Some(Kind::Armoury) = state.kind(touched) {
        armoury::armoury_touch(
            state,
            eng,
            actors.ids,
            actors.rules,
            actors.players,
            touched,
            other,
            actors.hooks,
        );
        airbox::airbox_touched(state, eng, touched);
    }
}

/// The Blocked of each class, by `Kind`, for the brush `pusher` that was blocked.
fn blocked_entity(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    pusher: u16,
    other: u16,
) {
    if let Some(Kind::FuncDoor | Kind::FuncWater | Kind::FuncDoorRotating) = state.kind(pusher) {
        doors::door_blocked(state, actors, eng, pusher, other);
    }
    if let Some(Kind::FuncRotating) = state.kind(pusher) {
        movers::rotating_blocked(state, actors, eng, pusher, other);
    }
    if let Some(Kind::FuncPendulum) = state.kind(pusher) {
        movers::pendulum_blocked(state, eng, pusher);
    }
    if let Some(Kind::FuncTrackTrain) = state.kind(pusher) {
        tracktrain::tracktrain_blocked(state, actors, eng, pusher, other);
    }
    if let Some(Kind::FuncPlat | Kind::FuncPlatRot | Kind::FuncTrackChange | Kind::FuncTrackAuto) =
        state.kind(pusher)
    {
        plats::plat_blocked(state, actors, eng, pusher, other);
    }
    if let Some(Kind::FuncTrain) = state.kind(pusher) {
        functrain::train_blocked(state, actors, eng, pusher, other);
    }
    if let Some(Kind::FuncVehicle) = state.kind(pusher) {
        vehicle::vehicle_blocked(state, actors, eng, pusher, other);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::weapons::WeaponId;

    /// MAKE_VECTORS leaves the engine's float AngleVectors result in `v_forward`; this is what
    /// later game calls observe.
    #[test]
    fn make_vectors_uses_the_engine_float_angle_vectors() {
        let [forward, right, up] = make_vectors([12.34567, 98.76543, -43.21098]);
        assert_eq!(
            forward.map(f32::to_bits),
            [0xbe187033, 0x3f7728c9, 0xbe5af0c6]
        );
        assert_eq!(
            right.map(f32::to_bits),
            [0x3f32b133, 0x3e82f19d, 0x3f2b39ff]
        );
        assert_eq!(up.map(f32::to_bits), [0xbf334fd9, 0x3d4b75ec, 0x3f36448c]);
    }

    /// ClientPutInServer normalizes before VecToAngles, including Vector::Normalize's zero
    /// direction fallback.
    #[test]
    fn intro_camera_zero_length_direction_looks_straight_up() {
        assert_eq!(
            player::join::camera_angles([10.0, 20.0, 30.0], [10.0, 20.0, 30.0]),
            [-90.0, 0.0, 0.0]
        );
    }

    /// CreateBaseline stores the render fields through `byte(...)`: out-of-range values wrap to
    /// their low byte, as the float-to-int cast and truncation do.
    #[test]
    fn create_baseline_wraps_render_fields_to_a_byte() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        let ent = EntVars {
            rendermode: 257,
            renderamt: 300.0,
            rendercolor: [256.0, -1.0, 255.0],
            renderfx: -1,
            ..EntVars::default()
        };
        let b = game.create_baseline(&mut eng, false, 9, &ent, 5, [0.0; 3], [0.0; 3]);
        assert_eq!(
            (b.rendermode, b.renderamt, b.rendercolor, b.renderfx),
            (1, 44, [0, 255, 255], 255)
        );
    }

    /// A player slot's baseline has the solid and movetype a living player sends, so a packet
    /// leaves them out.
    #[test]
    fn a_player_baseline_is_a_walking_slidebox() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        let (mins, maxs) = ([-16.0, -16.0, -36.0], [16.0, 16.0, 36.0]);
        let b = game.create_baseline(&mut eng, true, 3, &EntVars::default(), 99, mins, maxs);
        assert_eq!((b.solid, b.movetype), (3, 3));
        assert_eq!((b.mins, b.maxs, b.modelindex), (mins, maxs, 99));
        assert_eq!((b.colormap, b.friction, b.gravity), (3, 1.0, 1.0));
    }

    /// cl_pmove_version: the version the client asks for goes to its moves. A newer one than the
    /// server's is set back to 1.0 and the client is told; a command with no version changes
    /// nothing.
    #[test]
    fn a_client_asks_for_its_movement_version() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 8);
        game.players.insert(1, player::Player::default());
        for (cmd, want, told) in [
            ("cl_pmove_version 0.9", "0.9", false),
            ("cl_pmove_version", "0.9", false),
            ("cl_pmove_version 1.0", "1.0", false),
            ("cl_pmove_version new", "0", false),
            ("cl_pmove_version 1.0.1", "1.0", true),
            ("cl_pmove_version 2", "1.0", true),
        ] {
            eng.stuffs.clear();
            assert!(game.client_command(&mut eng, 1, cmd));
            let version = game.pmove_settings(&mut eng, 1).movement_version;
            assert_eq!(version, MovementVersion::parse(want), "{cmd}");
            let reply = (1, "cl_pmove_version 1.0\n".to_string());
            assert_eq!(eng.stuffs.contains(&reply), told, "{cmd}");
        }
    }

    /// UTIL_LogPrintf's `char string[1024]` keeps 1023 bytes, cut inside a UTF-8 sequence if that
    /// is where byte 1023 falls; the double shows the cut half as U+FFFD.
    #[test]
    fn util_log_printf_cuts_at_exactly_1023_bytes() {
        let mut eng = Double::new(8);
        let mut text = "a".repeat(1022);
        text.push('\u{e9}');
        text.push_str("tail\n");
        util_log_printf(&mut eng, &text);
        let want = format!("{}\u{fffd}", "a".repeat(1022));
        assert_eq!(eng.alerts, [(AlertType::Logged, want)]);
    }

    /// humans_join_team "ct" (any case) puts a new player on CT with no team menu sent: the team
    /// select takes the choice and HandleMenu_ChooseTeam runs after the menu and joining state are
    /// set. The class menu of CT follows.
    #[test]
    fn humans_join_team_ct_puts_a_new_player_on_ct_without_a_team_menu() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        eng.cvar_set_string(gs_hooks::surface::CvarRef::Name("humans_join_team"), "ct");
        game.server_activate(&mut eng, 8);
        for n in 0..2 {
            let spot = [("origin", "1088 -1000 224"), ("angles", "0 90 0")];
            entity(
                &mut game,
                &mut eng,
                4 + n,
                &[("classname", "info_player_deathmatch"), spot[0], spot[1]],
            );
            entity(
                &mut game,
                &mut eng,
                8 + n,
                &[("classname", "info_player_start"), spot[0], spot[1]],
            );
        }
        game.client_put_in_server(&mut eng, 1);
        game.player_pre_think(&mut eng, 1);
        eng.sent.clear();

        game.player_pre_think(&mut eng, 1);

        let p = &game.players[&1];
        assert_eq!(p.team, Some(player::Team::CounterTerrorist));
        assert_eq!(p.menu, player::Menu::ChooseAppearance);
        let vgui = game.ids.get(Msg::VGUIMenu);
        let sent = eng
            .sent
            .iter()
            .filter(|(_, kind, body)| {
                *kind == vgui && i32::from(body[0]) == player::hud::VGUI_MENU_TEAM
            })
            .count();
        assert_eq!(sent, 0, "no VGUI team menu");
    }

    /// The entity of client 1 goes through the GameDll methods the engine calls:
    /// jointeam 5 and joinclass 1 spawn it, and its entvars show the spawn.
    #[test]
    fn jointeam_then_joinclass_spawns_the_client_entity() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 8);
        entity(
            &mut game,
            &mut eng,
            4,
            &[
                ("classname", "info_player_deathmatch"),
                ("origin", "1088 -1000 224"),
                ("angles", "0 90 0"),
            ],
        );
        game.client_put_in_server(&mut eng, 1);
        game.player_pre_think(&mut eng, 1);
        game.player_pre_think(&mut eng, 1);
        assert!(game.client_command(&mut eng, 1, "jointeam 5"));
        assert!(game.client_command(&mut eng, 1, "joinclass 1"));
        game.player_pre_think(&mut eng, 1);
        let cd = game.client_data(&mut eng, 1, false);
        assert_eq!(cd.health, 100.0);
        assert_eq!(cd.deadflag, 0);
        // The round is in its freeze time, so ResetMaxSpeed gives 1.
        assert_eq!(cd.maxspeed, 1.0);
        let v = eng.ent(1).expect("client 1 exists");
        assert_eq!(v.flags & (1 << 26), 0, "FL_SPECTATOR is clear");
        assert_eq!(v.origin, [1088.0, -1000.0, 225.0]);
        assert_eq!(v.angles, [0.0, 90.0, 0.0]);
        assert_eq!(v.model, "models/player.mdl");
        assert_eq!(
            eng.ent(2).expect("client 2 exists").origin,
            [0.0; 3],
            "client 2 is not placed"
        );
        // Client 2 has no player yet, so its clientdata is the zeroed one an unplaced client gets
        // (UpdateClientData returns before it fills anything).
        assert_eq!(
            game.client_data(&mut eng, 2, false).deadflag,
            0,
            "client 2 has no player yet"
        );
        assert!(game.client_command(&mut eng, 1, "specmode 2"));
    }

    /// CHalfLifeTraining::PlayerSpawn prepares the player after the outer Spawn's prelude, calls
    /// the whole Spawn again, then lets the outer tail run. It never uses the multiplayer
    /// PlayerSpawn path, so the suit bit is absent.
    #[test]
    fn a_training_client_spawn_recurses_without_multiplayer_equipment() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        eng.cvar_set_float(CvarRef::Name("deathmatch"), 0.0);
        entity(&mut game, &mut eng, 0, &[("classname", "worldspawn")]);
        game.server_activate(&mut eng, 1);

        game.client_put_in_server(&mut eng, 1);

        assert_eq!(
            game.players[&1].num_spawns, 2,
            "the inner and outer Spawn both run"
        );
        assert_eq!(
            eng.ent(1).expect("training player").weapons & i32::MIN,
            0,
            "CHalfLifeMultiplay::PlayerSpawn does not give the suit bit"
        );
        let team_info = game.ids.get(Msg::TeamInfo);
        let score_info = game.ids.get(Msg::ScoreInfo);
        assert_eq!(
            eng.sent
                .iter()
                .rfind(|(_, kind, _)| *kind == team_info)
                .map(|(_, _, body)| body),
            Some(&vec![1, b'C', b'T', 0]),
            "the outer Spawn uses the team that training assigned before its inner Spawn"
        );
        assert_eq!(
            eng.sent
                .iter()
                .rfind(|(_, kind, _)| *kind == score_info)
                .map(|(_, _, body)| body),
            Some(&vec![1, 0, 0, 0, 0, 0, 0, 2, 0]),
            "the outer Spawn's ScoreInfo has the training CT team index"
        );
    }

    /// Training's GetPlayerSpawnSpot returns indexent(0) before any placement writes when the map
    /// has no info_player_start. Each recursive Spawn emits the exact engine error without its
    /// usual trailing newline.
    #[test]
    fn a_training_spawn_without_a_start_keeps_the_existing_placement() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        eng.cvar_set_float(CvarRef::Name("deathmatch"), 0.0);
        entity(&mut game, &mut eng, 0, &[("classname", "worldspawn")]);
        game.server_activate(&mut eng, 1);
        eng.alerts.clear();
        {
            let v = eng.ent_mut(1).expect("client edict");
            v.origin = [9.0, 8.0, 7.0];
            v.angles = [6.0, 5.0, 4.0];
            v.v_angle = [3.0, 2.0, 1.0];
            v.velocity = [-1.0, -2.0, -3.0];
            v.punchangle = [4.0, 5.0, 6.0];
            v.fixangle = 17;
        }

        game.client_put_in_server(&mut eng, 1);

        let v = eng.ent(1).expect("training player");
        assert_eq!(v.origin, [9.0, 8.0, 7.0]);
        assert_eq!(v.angles, [6.0, 5.0, 4.0]);
        assert_eq!(v.v_angle, [3.0, 2.0, 1.0]);
        assert_eq!(v.velocity, [-1.0, -2.0, -3.0]);
        assert_eq!(v.punchangle, [4.0, 5.0, 6.0]);
        assert_eq!(v.fixangle, 17);
        let errors: Vec<_> = eng
            .alerts
            .iter()
            .filter(|(kind, _)| *kind == AlertType::Error)
            .cloned()
            .collect();
        assert_eq!(
            errors,
            [
                (
                    AlertType::Error,
                    "PutClientInServer: no info_player_start on level".to_string(),
                ),
                (
                    AlertType::Error,
                    "PutClientInServer: no info_player_start on level".to_string(),
                ),
            ]
        );
    }

    /// InconsistentFile only asks the engine to kick while mp_consistency is enabled, and supplies
    /// the original disconnect text.
    #[test]
    fn inconsistent_file_follows_mp_consistency() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.cvar_register("mp_consistency", "1", gs_hooks::surface::fcvar::SERVER);
        game.game_init(&mut eng);
        assert_eq!(
            game.inconsistent_file(&mut eng, 1, "sound/a.wav"),
            Some("Server is enforcing file consistency for sound/a.wav\n".to_owned())
        );
        eng.cvar_set_float(gs_hooks::surface::CvarRef::Name("mp_consistency"), 0.0);
        assert_eq!(game.inconsistent_file(&mut eng, 1, "sound/a.wav"), None);
    }

    /// PlayerCustomization: a decal sets the frames of the spray, 1 to 7 of them
    /// (SetCustomDecalFrames). The next player in the slot has none.
    #[test]
    fn the_logo_of_a_player_sets_the_frames_of_his_spray() {
        const DECAL: i32 = 3;
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.client_put_in_server(&mut eng, 1);
        let frames = |game: &Game| game.players[&1].custom_spray_frames;
        for (brought, want) in [(1, 1), (7, 7), (0, -1), (3, 3), (8, -1), (2, 2), (-1, -1)] {
            game.player_customization(&mut eng, 1, DECAL, brought);
            assert_eq!(frames(&game), want, "{brought}");
        }
        game.player_customization(&mut eng, 1, DECAL, 5);
        eng.alerts.clear();
        for other in [0, 1, 2, 4, 8, -1] {
            game.player_customization(&mut eng, 1, other, 1);
            assert_eq!(frames(&game), 5);
        }
        game.player_customization(&mut eng, 2, DECAL, 1);
        let text = |end| {
            (
                AlertType::Console,
                format!("PlayerCustomization:  {end}!\n"),
            )
        };
        let unknown = text("Unknown customization type");
        let nobody = text("Couldn't get player");
        assert_eq!(
            eng.alerts,
            [unknown.clone(), unknown.clone(), unknown, nobody]
        );
        game.client_disconnect(&mut eng, 1);
        game.client_put_in_server(&mut eng, 1);
        assert_eq!(frames(&game), -1);
    }

    /// Enters one entity through the GameDll methods the engine calls for a map entity.
    fn entity(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) {
        for (k, v) in keys {
            game.key_value(eng, ent, k, v);
        }
        game.spawn(eng, ent);
    }

    /// ClientPutInServer places a joining client at the intro camera, dead and
    /// spectating, looking at the camera's target. jointeam and joinclass then spawn it.
    #[test]
    fn put_in_server_is_at_the_intro_camera_until_joinclass() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 8);
        entity(&mut game, &mut eng, 1, &[("classname", "worldspawn")]);
        entity(
            &mut game,
            &mut eng,
            2,
            &[
                ("classname", "trigger_camera"),
                ("origin", "-1024 2688 208"),
                ("target", "cam4a"),
            ],
        );
        entity(
            &mut game,
            &mut eng,
            3,
            &[
                ("classname", "info_target"),
                ("targetname", "cam4a"),
                ("origin", "-256 2144 -88"),
            ],
        );
        entity(
            &mut game,
            &mut eng,
            4,
            &[
                ("classname", "info_player_start"),
                ("origin", "100 200 300"),
            ],
        );
        game.client_put_in_server(&mut eng, 5);
        let v = eng.ent(5).expect("client 5 exists");
        assert_eq!(v.origin, [-1024.0, 2688.0, 208.0]);
        assert_eq!(v.fixangle, gs_hooks::surface::FIXANGLE_ABSOLUTE);
        assert!((v.angles[0].rem_euclid(360.0) - 17.46).abs() < 0.05);
        assert!((v.angles[1].rem_euclid(360.0) - 324.7).abs() < 0.1);
        assert_ne!(v.flags & (1 << 26), 0, "FL_SPECTATOR is set");
        let cd = game.client_data(&mut eng, 5, false);
        assert_eq!(cd.health, 100.0);
        assert_eq!(i32::from(eng.ent(5).expect("client 5").deadflag), 2);
        game.player_pre_think(&mut eng, 5);
        game.player_pre_think(&mut eng, 5);
        assert!(game.client_command(&mut eng, 5, "jointeam 2"));
        assert!(game.client_command(&mut eng, 5, "joinclass 1"));
        game.player_pre_think(&mut eng, 5);
        assert_eq!(eng.ent(5).map(|v| v.origin), Some([100.0, 200.0, 301.0]));
    }

    /// A waiting player advances through trigger_camera entities every six seconds and wraps to the
    /// first one (CBasePlayer::JoiningThink).
    #[test]
    fn a_waiting_player_cycles_the_intro_cameras() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 8);
        entity(&mut game, &mut eng, 1, &[("classname", "worldspawn")]);
        for (ent, origin, target, target_origin) in [
            (2, "0 0 0", "first", "10 0 0"),
            (3, "100 0 0", "second", "100 10 0"),
        ] {
            entity(
                &mut game,
                &mut eng,
                ent,
                &[
                    ("classname", "trigger_camera"),
                    ("origin", origin),
                    ("target", target),
                ],
            );
            entity(
                &mut game,
                &mut eng,
                ent + 2,
                &[
                    ("classname", "info_target"),
                    ("targetname", target),
                    ("origin", target_origin),
                ],
            );
        }
        // CHalfLifeMultiplay::Think counts the cameras (m_bMapHasCameras).
        game.start_frame(&mut eng);
        game.client_put_in_server(&mut eng, 7);
        eng.set_time(6.0);
        game.player_pre_think(&mut eng, 7);
        assert_eq!(eng.ent(7).map(|v| v.origin), Some([100.0, 0.0, 0.0]));
        eng.set_time(12.0);
        game.player_pre_think(&mut eng, 7);
        assert_eq!(eng.ent(7).map(|v| v.origin), Some([0.0, 0.0, 0.0]));
    }

    /// A first camera without a target leaves the player at its spawn. Its timer is zero, so it
    /// takes no later camera (ClientPutInServer and JoiningThink).
    #[test]
    fn an_unresolved_intro_camera_leaves_the_player_at_its_spawn() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 8);
        entity(&mut game, &mut eng, 1, &[("classname", "worldspawn")]);
        entity(
            &mut game,
            &mut eng,
            2,
            &[
                ("classname", "trigger_camera"),
                ("origin", "0 0 0"),
                ("target", "missing"),
            ],
        );
        entity(
            &mut game,
            &mut eng,
            3,
            &[
                ("classname", "trigger_camera"),
                ("origin", "100 0 0"),
                ("target", "present"),
            ],
        );
        entity(
            &mut game,
            &mut eng,
            4,
            &[
                ("classname", "info_target"),
                ("targetname", "present"),
                ("origin", "100 10 0"),
            ],
        );
        entity(
            &mut game,
            &mut eng,
            5,
            &[("classname", "info_player_deathmatch"), ("origin", "1 2 3")],
        );
        game.client_put_in_server(&mut eng, 7);
        assert_eq!(eng.ent(7).map(|v| v.origin), Some([1.0, 2.0, 4.0]));
        game.player_pre_think(&mut eng, 7);
        assert_eq!(eng.ent(7).map(|v| v.origin), Some([1.0, 2.0, 4.0]));
    }

    /// showbriefing displays maps/default.txt in 50-byte ShowMenu portions, and attack closes it
    /// before weapon input can consume that attack.
    #[test]
    fn showbriefing_sends_the_map_text_and_attack_closes_it() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.files.insert("maps/default.txt".into(), vec![b'b'; 55]);
        spawned_player(&mut game, &mut eng);
        assert!(game.client_command(&mut eng, 1, "showbriefing"));
        let show = game.ids.get(Msg::ShowMenu);
        assert_eq!(
            eng.sent,
            vec![
                (
                    MsgDest::One(1),
                    show,
                    [vec![255, 255, 255, 1], vec![b'b'; 50], vec![0]].concat()
                ),
                (
                    MsgDest::One(1),
                    show,
                    [vec![255, 255, 255, 0], vec![b'b'; 5], vec![0]].concat()
                ),
            ]
        );
        eng.sent.clear();
        eng.ent_mut(1).expect("player").button = crate::consts::IN_ATTACK;
        game.player_pre_think(&mut eng, 1);
        assert_eq!(
            eng.sent
                .iter()
                .filter(|(_, kind, _)| *kind == show)
                .collect::<Vec<_>>(),
            vec![&(MsgDest::One(1), show, vec![0, 0, 0, 0, 0],)]
        );
    }

    /// Without a camera, a joining client stays at the first Terrorist spot, where the Spawn of
    /// ClientPutInServer puts a player with no team.
    #[test]
    fn put_in_server_without_a_camera_is_at_a_terrorist_spawn_spot() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 8);
        entity(
            &mut game,
            &mut eng,
            4,
            &[("classname", "info_player_deathmatch"), ("origin", "1 2 3")],
        );
        entity(
            &mut game,
            &mut eng,
            5,
            &[
                ("classname", "info_player_start"),
                ("origin", "100 200 300"),
            ],
        );
        game.client_put_in_server(&mut eng, 1);
        assert_eq!(eng.ent(1).map(|v| v.origin), Some([1.0, 2.0, 4.0]));
    }

    /// Puts client 1 in the server at the spawn spot, then joins it as the probe does.
    fn joined_client(game: &mut Game, eng: &mut Double) {
        game.game_init(eng);
        game.server_activate(eng, 8);
        entity(
            game,
            eng,
            4,
            &[
                ("classname", "info_player_start"),
                ("origin", "100 200 300"),
            ],
        );
        game.client_put_in_server(eng, 1);
        game.player_pre_think(eng, 1);
        game.player_pre_think(eng, 1);
        assert!(game.client_command(eng, 1, "jointeam 2"));
        assert!(game.client_command(eng, 1, "joinclass 1"));
    }

    /// With mp_flashlight 1 the flashlight bit clears. The weapons stay hidden, since this game
    /// has no worldspawn and so no default items.
    #[test]
    fn mp_flashlight_on_clears_the_flashlight_hide_bit() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        eng.cvar_register("mp_flashlight", "1", 0);
        joined_client(&mut game, &mut eng);
        eng.sent.clear();
        game.player_pre_think(&mut eng, 1);
        let kind = game.ids.get(Msg::HideWeapon);
        let bodies: Vec<Vec<u8>> = eng
            .sent
            .iter()
            .filter(|(_, k, _)| *k == kind)
            .map(|(_, _, b)| b.clone())
            .collect();
        assert_eq!(bodies, vec![vec![1]]);
    }

    /// The bodies the PreThink that runs GetIntoGame sends, byte for byte, in order.
    #[test]
    fn first_pre_think_sends_the_hud_state_then_nothing_new() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        joined_client(&mut game, &mut eng);
        eng.sent.clear();
        game.player_pre_think(&mut eng, 1);
        let to_1 = |kind: u8, body: &[u8]| (MsgDest::One(1), kind, body.to_vec());
        let expected = [
            // Health 100 went out during the team select and is unchanged, so it is not sent again:
            // Spawn does not reset m_iClientHealth. HideWeapon: Spawn hides the weapons, and
            // PreThink has set FLASHLIGHT while mp_flashlight is 0, so the byte is 3.
            to_1(game.ids.get(Msg::HideWeapon), &[3]),
            to_1(game.ids.get(Msg::Crosshair), &[0]),
            // SetFOV: DEFAULT_FOV = 90.
            to_1(game.ids.get(Msg::SetFOV), &[90]),
            (MsgDest::Spec, game.ids.get(Msg::HLTV), vec![1, 90]),
            // Battery: a short 0 (armorvalue starts at zero).
            to_1(game.ids.get(Msg::Battery), &[0, 0]),
            // Damage: save 0, take 0, the shown bits 0, then the origin (100, 200, 301) as
            // WRITE_COORD, value * 8 truncated: 800, 1600, 2408.
            to_1(
                game.ids.get(Msg::Damage),
                &[0, 0, 0, 0, 0, 0, 0x20, 0x03, 0x40, 0x06, 0x68, 0x09],
            ),
            // FlashBat: 99 charges to 100 once the time (10) passes flash_light_time (1).
            to_1(game.ids.get(Msg::FlashBat), &[100]),
            // Train 0: Spawn sets m_iTrain = TRAIN_NEW.
            to_1(game.ids.get(Msg::Train), &[0]),
            // StatusIcon 1 "buyzone" 0 160 0: the spawn point is in the implied buy zone.
            to_1(
                game.ids.get(Msg::StatusIcon),
                &[1, b'b', b'u', b'y', b'z', b'o', b'n', b'e', 0, 0, 160, 0],
            ),
            to_1(game.ids.get(Msg::HealthInfo), &[1, 100, 0, 0, 0]),
            to_1(game.ids.get(Msg::Account), &[1, 0x20, 0x03, 0, 0]),
            // The defuser state of RemoveAllItems.
            to_1(game.ids.get(Msg::ItemStatus), &[0]),
            // CurWeapon 0 0 0: RemoveAllItems' end, which OnSpawnEquip runs for a player that was
            // not killed, after the HUD block and before BarTime.
            to_1(game.ids.get(Msg::CurWeapon), &[0, 0, 0]),
        ];
        // Spawn sends the HUD state inline, then the CurWeapon of RemoveAllItems, before BarTime.
        let bar_time = game.ids.get(Msg::BarTime);
        let bar = eng
            .sent
            .iter()
            .position(|(_, k, _)| *k == bar_time)
            .expect("Spawn sends BarTime");
        let hud_state = bar - expected.len();
        assert_eq!(eng.sent[hud_state..bar], expected[..]);
        // The SetFOV copies m_iFOV to pev->fov.
        assert_eq!(eng.ent(1).unwrap().fov, 90.0);

        eng.sent.clear();
        game.player_pre_think(&mut eng, 1);
        // Only the buy zone hint of the original goes out: the HUD is unchanged.
        let hint = game.ids.get(Msg::HudTextArgs);
        let sent: Vec<u8> = eng.sent.iter().map(|(_, k, _)| *k).collect();
        assert_eq!(sent, vec![hint], "nothing changed but the hint");
    }

    /// A new client that sends `specmode 2`, through two PreThinks at time 3. The messages are the
    /// original server's, in order, with a 130-byte motd.txt, which sends three MOTD chunks after
    /// ServerName. VGUIMenu comes on the second PreThink: PlayerThink runs first there.
    #[test]
    fn a_new_client_gets_the_init_hud_then_the_team_select_on_the_second_pre_think() {
        use Msg::*;
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(3.0);
        eng.cvar_register("hostname", "Test Server", 0);
        eng.cvar_register("motdfile", "motd.txt", 0);
        eng.files.insert("motd.txt".into(), vec![b'm'; 130]);
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 8);
        entity(
            &mut game,
            &mut eng,
            4,
            &[
                ("classname", "info_player_start"),
                ("origin", "100 200 300"),
            ],
        );
        game.client_put_in_server(&mut eng, 1);
        assert!(game.client_command(&mut eng, 1, "specmode 2"));
        game.player_pre_think(&mut eng, 1);
        game.player_pre_think(&mut eng, 1);

        let names: Vec<Msg> = eng
            .sent
            .iter()
            // Not svc_setview and svc_roomtype, the engine's own messages.
            .filter(|(_, kind, _)| ![5, 37].contains(kind))
            .map(|(_, kind, _)| {
                Msg::ALL
                    .into_iter()
                    .find(|m| game.ids.get(*m) == *kind)
                    .expect("every user message is registered")
            })
            .collect();
        let ammo = names.iter().filter(|m| **m == AmmoX).count();
        assert_eq!(ammo, 32, "one AmmoX for each ammo slot");
        let names: Vec<Msg> = names.into_iter().filter(|m| *m != AmmoX).collect();
        assert_eq!(
            names,
            vec![
                // put_in_server: the messages of its Spawn, then the connect text.
                NVGToggle,
                BarTime,
                ScoreAttrib,
                TeamInfo,
                ScoreInfo,
                ScreenFade,
                RoundTime,
                TextMsg,
                // specmode 2 (ADStop), then the first PreThink: JoiningThink, then the m_fInitHUD
                // block (InitHUD, the joining player's scoreboard), then the HUD state.
                ADStop,
                ShowMenu,
                ItemStatus,
                ResetHUD,
                InitHUD,
                GameMode,
                ViewMode,
                ScoreInfo,
                ShadowIdx,
                ServerName,
                MOTD,
                MOTD,
                MOTD,
                ScoreInfo,
                TeamScore,
                TeamScore,
                AllowSpec,
                ForceCam,
                TeamInfo,
                ScoreAttrib,
                HealthInfo,
                Account,
                Money,
                StatusIcon,
                ScoreAttrib,
                RoundTime,
                TeamScore,
                TeamScore,
                HideWeapon,
                Crosshair,
                SetFOV,
                HLTV,
                Health,
                Battery,
                Damage,
                FlashBat,
                Train,
                // The second PreThink: PlayerThink's team select.
                VGUIMenu,
            ]
        );

        let bodies = |m: Msg| -> Vec<Vec<u8>> {
            let kind = game.ids.get(m);
            eng.sent
                .iter()
                .filter(|(_, k, _)| *k == kind)
                .map(|(_, _, b)| b.clone())
                .collect()
        };
        // GameMode: the byte 1.
        assert_eq!(bodies(GameMode), vec![vec![1]]);
        // ServerName: the hostname cvar as a string.
        assert_eq!(bodies(ServerName), vec![b"Test Server\0".to_vec()]);
        // MOTD: 130 bytes in chunks of 60, 60 and 10, the flag 1 only on the last.
        let motd = |flag: u8, n: usize| {
            let mut b = vec![flag];
            b.extend(vec![b'm'; n]);
            b.push(0);
            b
        };
        assert_eq!(bodies(MOTD), vec![motd(0, 60), motd(0, 60), motd(1, 10)]);
        // TeamScore: InitHUD TERRORIST then CT, then CT then TERRORIST in the block.
        // Both are 0 wins at the constructor's round state.
        assert_eq!(
            bodies(TeamScore),
            vec![
                b"TERRORIST\0\0\0".to_vec(),
                b"CT\0\0\0".to_vec(),
                b"CT\0\0\0".to_vec(),
                b"TERRORIST\0\0\0".to_vec(),
            ]
        );
        // Money: m_iAccount = mp_startmoney = 800 as a long, then a byte 0.
        assert_eq!(bodies(Money), vec![vec![0x20, 0x03, 0, 0, 0]]);
        // StatusIcon: the c4 hide of SetBombIcon. STATUSICON_HIDE is 0.
        assert_eq!(bodies(StatusIcon), vec![vec![0, b'c', b'4', 0]]);
        // ScoreAttrib: the joining player lives in the Spawn of ClientPutInServer, then is dead,
        // SCORE_STATUS_DEAD = 1, with its entity 1. SetScoreAttrib runs in that Spawn, in InitHUD
        // and in SetBombIcon.
        assert_eq!(
            bodies(ScoreAttrib),
            vec![vec![1, 0], vec![1, 1], vec![1, 1]]
        );
        // RoundTime: m_iRoundTimeSecs 8 (the constructor, mp_freezetime 6 + 2) less the time 3
        // (GetRoundRemainingTime) is 5 seconds, a short.
        assert_eq!(bodies(RoundTime), vec![vec![5, 0]; 2]);
        // VGUIMenu: the team menu (2), the keys 1|2|5|6 = 51 as a short, then -1 and 0, and the
        // text " " with its NUL.
        assert_eq!(bodies(VGUIMenu), vec![vec![2, 51, 0, 255, 0, b' ', 0]]);
    }

    /// The health that changed is sent, as the client's copy differs. The scoreboard then sends
    /// HealthInfo and Account to each client, since the health moved, in that order after the
    /// Health message.
    #[test]
    fn a_changed_health_sends_health_then_the_scoreboard() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        joined_client(&mut game, &mut eng);
        game.player_pre_think(&mut eng, 1);
        // The second PreThink sends the buy zone hint.
        game.player_pre_think(&mut eng, 1);
        eng.ent_mut(1).expect("client 1 exists").health = 42.0;
        eng.sent.clear();
        game.player_pre_think(&mut eng, 1);
        // The joined client is alone, so each scoreboard message goes to it once.
        let health_info = vec![1, 42, 0, 0, 0];
        let account = vec![1, 32, 3, 0, 0];
        assert_eq!(
            eng.sent,
            vec![
                (MsgDest::One(1), game.ids.get(Msg::Health), vec![42]),
                (MsgDest::One(1), game.ids.get(Msg::HealthInfo), health_info),
                (MsgDest::One(1), game.ids.get(Msg::Account), account),
            ]
        );
    }

    /// A joining client gets the intro's menu reset and the item bits on the first PreThink
    /// (JoiningThink SHOWLTEXT), then the team select VGUIMenu on the next one (PlayerThink).
    #[test]
    fn a_joining_client_gets_the_team_select_menu_on_the_second_pre_think() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 8);
        entity(
            &mut game,
            &mut eng,
            4,
            &[
                ("classname", "info_player_start"),
                ("origin", "100 200 300"),
            ],
        );
        game.client_put_in_server(&mut eng, 1);
        eng.sent.clear();
        game.player_pre_think(&mut eng, 1);
        let to_1 = |kind: u8, body: &[u8]| (MsgDest::One(1), kind, body.to_vec());
        let joining = vec![
            // ResetMenu: an empty ShowMenu.
            to_1(game.ids.get(Msg::ShowMenu), &[0, 0, 0, 0, 0]),
            // SendItemStatus: no items.
            to_1(game.ids.get(Msg::ItemStatus), &[0]),
        ];
        assert_eq!(&eng.sent[..2], joining.as_slice());

        eng.sent.clear();
        game.player_pre_think(&mut eng, 1);
        // VGUI_Menu_Team = 2 with the keys 1, 2, 5 and 6 (spectators allowed, allow_spectators 1.0)
        // = 51, the "-1" display time and the " " string.
        assert_eq!(
            eng.sent,
            vec![to_1(
                game.ids.get(Msg::VGUIMenu),
                &[2, 51, 0, 255, 0, b' ', 0]
            )]
        );
    }

    /// With _vgui_menus 0 the team select is the old ShowMenu text.
    #[test]
    fn a_client_without_vgui_menus_gets_the_team_select_as_a_show_menu() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 8);
        assert_eq!(
            game.client_user_info_changed(&mut eng, 1, "\\name\\bob\\_vgui_menus\\0\\"),
            None
        );
        entity(
            &mut game,
            &mut eng,
            4,
            &[
                ("classname", "info_player_start"),
                ("origin", "100 200 300"),
            ],
        );
        game.client_put_in_server(&mut eng, 1);
        game.player_pre_think(&mut eng, 1);
        eng.sent.clear();
        game.player_pre_think(&mut eng, 1);
        // ShowMenu: bits 51, time -1, need_more 0, then "#Team_Select_Spect".
        let mut body = vec![51, 0, 255, 0];
        body.extend_from_slice(b"#Team_Select_Spect");
        body.push(0);
        assert_eq!(
            eng.sent,
            vec![(MsgDest::One(1), game.ids.get(Msg::ShowMenu), body)]
        );
    }

    /// specmode 2 sends an empty ADStop to the client; specmode 3 sends nothing.
    #[test]
    fn specmode_two_sends_adstop_and_three_sends_nothing() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 8);
        game.client_put_in_server(&mut eng, 1);
        eng.sent.clear();
        assert!(game.client_command(&mut eng, 1, "specmode 2"));
        assert_eq!(
            eng.sent,
            vec![(MsgDest::One(1), game.ids.get(Msg::ADStop), vec![])]
        );
        eng.sent.clear();
        assert!(game.client_command(&mut eng, 1, "specmode 3"));
        assert_eq!(eng.sent, vec![]);
    }

    /// specmode 3 on an observer switches it to OBS_ROAMING. On a player who is not observing it
    /// only stores m_iObserverLastMode.
    #[test]
    fn observer_specmode_three_switches_to_roaming_and_a_player_only_stores_it() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        spawned_player(&mut game, &mut eng);
        assert!(game.client_command(&mut eng, 1, "specmode 3"));
        assert_eq!(eng.ent(1).unwrap().iuser1, 0);
        assert_eq!(game.players[&1].observer_last_mode, 3);

        eng.ent_mut(1).unwrap().iuser1 = player::OBS_CHASE_FREE;
        game.players.get_mut(&1).unwrap().can_switch_observer_modes = true;
        assert!(game.client_command(&mut eng, 1, "specmode 3"));
        assert_eq!(eng.ent(1).unwrap().iuser1, player::OBS_ROAMING);
    }

    /// Client 1 is a spawned player at the spawn point, ready to take weapons.
    fn spawned_player(game: &mut Game, eng: &mut Double) {
        spawned_player_on(game, eng, "jointeam 5");
    }

    /// Client 1 joined with `team` (jointeam 5 is a T here) and has its appearance menu open.
    fn at_appearance_menu(game: &mut Game, eng: &mut Double, team: &str) {
        game.game_init(eng);
        game.server_activate(eng, 8);
        // worldspawn precaches the weapons, so the registry knows the ammo names.
        entity(game, eng, 0, &[("classname", "worldspawn")]);
        entity(
            game,
            eng,
            4,
            &[
                ("classname", "info_player_deathmatch"),
                ("origin", "1088 -1000 224"),
                ("angles", "0 90 0"),
            ],
        );
        game.client_put_in_server(eng, 1);
        game.player_pre_think(eng, 1);
        game.player_pre_think(eng, 1);
        assert!(game.client_command(eng, 1, team));
    }

    /// Client 1 spawned, with `team` picked and appearance 1 chosen.
    fn spawned_player_on(game: &mut Game, eng: &mut Double, team: &str) {
        at_appearance_menu(game, eng, team);
        assert!(game.client_command(eng, 1, "joinclass 1"));
        game.player_pre_think(eng, 1);
        // The weapon precache frees its temporary edicts, which are not the tests' removals.
        eng.sent.clear();
        eng.removed.clear();
    }

    /// ClientKill, then CBasePlayer::Kill. The first kill of a living player is a self-kill: a
    /// DeathMsg with the player as killer and victim and the weapon "world", and one frag lost
    ///. A kill inside the one-second gate does nothing. A kill after the gate finds the
    /// player out of the game (Kill returns false on iuser1, which fadetoblack 0 set to
    /// OBS_CHASE_FREE).
    #[test]
    fn client_kill_kills_a_living_player_once_and_costs_a_frag() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        spawned_player(&mut game, &mut eng);
        let kind = game.ids.get(Msg::DeathMsg);
        let notices = |eng: &Double| -> Vec<Vec<u8>> {
            eng.sent
                .iter()
                .filter(|(_, k, _)| *k == kind)
                .map(|(_, _, b)| b.clone())
                .collect()
        };

        game.client_kill(&mut eng, 1);
        let got = notices(&eng);
        assert_eq!(got.len(), 1, "one DeathMsg for the kill");
        assert_eq!(&got[0][..3], &[1, 1, 0], "killer, victim, not a headshot");
        assert!(got[0].ends_with(b"world\0"), "weapon: {:?}", got[0]);
        assert_eq!(eng.ent(1).expect("player").frags, -1.0);
        assert_eq!(game.players[&1].deaths, 1);

        eng.set_time(10.5);
        game.client_kill(&mut eng, 1);
        eng.set_time(11.0);
        game.client_kill(&mut eng, 1);
        assert_eq!(notices(&eng).len(), 1, "no second DeathMsg");
        assert_eq!(eng.ent(1).expect("player").frags, -1.0, "no second frag");
    }

    /// PlayerDeathThink, and SpawnClientSideCorpse. The kill sets the think; the first think makes
    /// the body DEAD_DEAD and stamps m_fDeadTime. Three seconds on (HasTimePassedSinceDeath), one
    /// ClCorpse goes to every client with the userinfo model, and the observer flag keeps the later
    /// thinks from sending another.
    #[test]
    fn a_dead_player_gets_one_corpse_three_seconds_after_its_death() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        spawned_player(&mut game, &mut eng);
        eng.infos
            .insert((1, "model".to_string()), "urban".to_string());
        let corpse = game.ids.get(Msg::ClCorpse);
        let corpses = |eng: &Double| eng.sent.iter().filter(|(_, k, _)| *k == corpse).count();

        game.client_kill(&mut eng, 1);
        eng.sent.clear();
        let dead_at = play_death_until_dead(&mut game, &mut eng);
        assert_eq!(game.players[&1].dead_time, dead_at, "m_fDeadTime");
        eng.set_time(dead_at + 2.9);
        game.think(&mut eng, 1);
        assert_eq!(corpses(&eng), 0, "no corpse before three seconds");
        eng.set_time(dead_at + 3.1);
        game.think(&mut eng, 1);
        assert_eq!(corpses(&eng), 1, "one corpse at three seconds");
        let body = eng
            .sent
            .iter()
            .find(|(_, k, _)| *k == corpse)
            .map(|(_, _, b)| b.clone())
            .expect("corpse");
        // "urban" and its NUL, three longs, three coords, the time, sequence, body, team, index.
        assert_eq!(&body[..6], b"urban\0", "model from the userinfo");
        assert_eq!(body.len(), 6 + 12 + 6 + 4 + 4, "the ClCorpse layout");
        eng.set_time(dead_at + 3.3);
        game.think(&mut eng, 1);
        assert_eq!(corpses(&eng), 1, "no second ClCorpse");
    }

    /// Under an mp_dying_time of less than 3 seconds the corpse gets the length of the animation
    /// as its time, below zero: here the 2 of the cvar, as the body has no sequence.
    #[test]
    fn a_short_dying_time_is_the_time_of_the_corpse() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        spawned_player(&mut game, &mut eng);
        eng.cvar_set_float(gs_hooks::surface::CvarRef::Name("mp_dying_time"), 2.0);
        eng.infos
            .insert((1, "model".to_string()), "urban".to_string());
        game.client_kill(&mut eng, 1);
        let dead_at = play_death_until_dead(&mut game, &mut eng);
        eng.sent.clear();
        eng.set_time(dead_at + 2.1);
        eng.ent_mut(1).expect("player").animtime = dead_at + 2.1;
        game.think(&mut eng, 1);

        let corpse = game.ids.get(Msg::ClCorpse);
        let (_, _, body) = eng
            .sent
            .iter()
            .find(|(_, kind, _)| *kind == corpse)
            .expect("the corpse");
        // "urban" and its NUL, three longs and three coords come before the time.
        assert_eq!(body[24..28], (-200_i32).to_le_bytes());
    }

    /// Spawn gives a sniper rifle its view model back when the player has none, as after a
    /// mounted gun. Any other weapon stays without one, and another view model stays.
    #[test]
    fn a_survivor_with_a_sniper_rifle_gets_its_view_model_back() {
        use weapons::WeaponId;
        const GUN: u16 = 7;
        for (weapon, before, after) in [
            (WeaponId::Awp, "", "models/v_awp.mdl"),
            (WeaponId::G3sg1, "", "models/v_g3sg1.mdl"),
            (WeaponId::Scout, "", "models/v_scout.mdl"),
            (WeaponId::Sg550, "", "models/v_sg550.mdl"),
            (WeaponId::Ak47, "", ""),
            (WeaponId::Awp, "models/v_mine.mdl", "models/v_mine.mdl"),
        ] {
            let mut game = Game::default();
            let mut eng = Double::new(8);
            spawned_player(&mut game, &mut eng);
            let gun = weapons::base::Weapon::new(weapon);
            game.state.weapons.set(GUN, gun);
            game.players.get_mut(&1).expect("player").active = Some(GUN);
            eng.ent_mut(1).expect("player").viewmodel = before.to_string();
            respawn(&mut game, &mut eng);
            assert_eq!(
                eng.ent(1).expect("player").viewmodel,
                after,
                "{weapon:?} with {before:?}"
            );
        }
    }

    /// A flash of the last life does not make a kill of the new one a blind kill.
    #[test]
    fn a_spawn_ends_the_flash_of_the_last_life() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        spawned_player(&mut game, &mut eng);
        let player = game.players.get_mut(&1).expect("player");
        player.blind_start_time = 4.0;
        player.blind_hold_time = 2.0;
        player.blind_fade_time = 5.0;
        player.blind_alpha = 255;
        respawn(&mut game, &mut eng);
        let p = &game.players[&1];
        assert_eq!(
            (p.blind_start_time, p.blind_hold_time, p.blind_fade_time),
            (0.0, 0.0, 0.0)
        );
        assert_eq!(p.blind_alpha, 0);
    }

    /// RoundRespawn of client 1.
    fn respawn(game: &mut Game, eng: &mut Double) {
        player::spawn::round_respawn(
            eng,
            &game.ids,
            1,
            &mut game.players,
            &mut game.state,
            &mut game.rules,
            combat_of(&mut game.combat_hooks),
        );
    }

    /// Runs each frame's PreThink, which runs PlayerDeathThink for a dying player, from 10.1 s
    /// until the body is DEAD_DEAD. The death animation holds the dying state while its sequence
    /// plays. Returns the time of the frame that made it DEAD_DEAD. The double has no sequence
    /// data, so the animation's end is set here (the studio frame advance would set it, anim.rs).
    fn play_death_until_dead(game: &mut Game, eng: &mut Double) -> f32 {
        play_death_from(game, eng, 10.0)
    }

    /// `play_death_until_dead` for a death at `start`: the frames run from start + 0.1 s.
    fn play_death_from(game: &mut Game, eng: &mut Double, start: f32) -> f32 {
        if let Some(p) = game.players.get_mut(&1) {
            p.anim.sequence_finished = true;
        }
        for step in 1..=300 {
            let t = start + 0.1 * step as f32;
            eng.set_time(t);
            game.player_pre_think(eng, 1);
            if eng.ent(1).expect("player").deadflag == 2 {
                return t;
            }
        }
        panic!("the body never became DEAD_DEAD");
    }

    /// PlayerDeathThink's respawn gate. A player who spawned this round has a spawn count above 0,
    /// so FPlayerCanRespawn is false and the dead player waits with a 0.1 s think.
    #[test]
    fn a_player_who_spawned_this_round_stays_dead_on_its_think() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        spawned_player(&mut game, &mut eng);
        game.client_kill(&mut eng, 1);
        let dead_at = play_death_until_dead(&mut game, &mut eng);
        assert_eq!(eng.ent(1).expect("player").deadflag, 2, "still DEAD_DEAD");
        let next = eng.ent(1).expect("player").nextthink;
        assert!(
            (next - (dead_at + 0.1)).abs() < 1e-4,
            "next think 0.1 s later: {next}"
        );
    }

    /// RoundRespawn's team-kill punishment. With mp_tkpunish 1 a killer of a teammate spawns and is
    /// killed at once; with 0 it lives.
    #[test]
    fn a_team_killer_is_punished_at_the_next_round_only_with_mp_tkpunish() {
        for (cvar, punished) in [(1.0_f32, true), (0.0, false)] {
            let mut game = Game::default();
            let mut eng = Double::new(8);
            spawned_player(&mut game, &mut eng);
            eng.cvar_set_float(gs_hooks::surface::CvarRef::Name("mp_tkpunish"), cvar);
            game.players
                .get_mut(&1)
                .expect("player")
                .just_killed_teammate = true;
            player::spawn::round_respawn(
                &mut eng,
                &game.ids,
                1,
                &mut game.players,
                &mut game.state,
                &mut game.rules,
                combat_of(&mut game.combat_hooks),
            );
            let dead = eng.ent(1).expect("player").deadflag != 0;
            assert_eq!(dead, punished, "mp_tkpunish {cvar}");
        }
    }

    /// Killed's forced hints: a punished team killer gets "#Hint_cannot_play_because_tk" and the
    /// flag is cleared, then "#Spec_Duck" comes once, both while dead and whatever the client's
    /// hint setting.
    #[test]
    fn a_punished_team_killer_gets_the_tk_and_spec_duck_hints_at_death() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        spawned_player(&mut game, &mut eng);
        let player = game.players.get_mut(&1).expect("player");
        player.punished_for_tk = true;
        player.show_hints = false;
        player.hint_queue.reset();
        game.client_kill(&mut eng, 1);
        let player = &game.players[&1];
        assert!(!player.punished_for_tk);
        assert_eq!(
            player.hint_queue.texts(),
            ["#Hint_cannot_play_because_tk", "#Spec_Duck"]
        );
        assert_ne!(player.display_history & player::hint::DHF_SPEC_DUCK, 0);
    }

    /// The userinfo model. A CT's first appearance is urban, and a userinfo model "foo" on a CT
    /// with gign is set back to gign.
    #[test]
    fn the_userinfo_model_follows_the_team_and_appearance() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        spawned_player(&mut game, &mut eng);
        // A T with terror: a userinfo model "foo" is set back to terror (SetPlayerModel).
        eng.key_sets.clear();
        game.client_user_info_changed(&mut eng, 1, "\\name\\tester\\model\\foo");
        assert!(
            eng.key_sets
                .iter()
                .any(|(e, k, v)| *e == 1 && k == "model" && v == "terror"),
            "userinfo model reset to terror: {:?}",
            eng.key_sets
        );
        // A CT with gign, set directly on the row: the same userinfo change gives gign.
        if let Some(p) = game.players.get_mut(&1) {
            p.team = Some(player::Team::CounterTerrorist);
            p.model = player::ModelName::Gign;
        }
        eng.key_sets.clear();
        game.client_user_info_changed(&mut eng, 1, "\\name\\tester\\model\\foo");
        assert!(
            eng.key_sets
                .iter()
                .any(|(e, k, v)| *e == 1 && k == "model" && v == "gign"),
            "userinfo model reset to gign: {:?}",
            eng.key_sets
        );
    }

    /// A second death gets a second corpse. The first corpse sets PFLAG_OBSERVER, and Spawn clears
    /// it with `m_afPhysicsFlags = 0`, so the round respawn (RoundRespawn) lets the next death send
    /// its own ClCorpse three seconds on.
    #[test]
    fn a_second_death_gets_a_corpse_too() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        spawned_player(&mut game, &mut eng);
        eng.infos
            .insert((1, "model".to_string()), "urban".to_string());
        let corpse = game.ids.get(Msg::ClCorpse);
        let corpses = |eng: &Double| eng.sent.iter().filter(|(_, k, _)| *k == corpse).count();

        game.client_kill(&mut eng, 1);
        let dead_at = play_death_until_dead(&mut game, &mut eng);
        eng.set_time(dead_at + 3.1);
        game.think(&mut eng, 1);
        assert_eq!(corpses(&eng), 1, "the first corpse");

        eng.set_time(dead_at + 4.0);
        {
            player::spawn::round_respawn(
                &mut eng,
                &game.ids,
                1,
                &mut game.players,
                &mut game.state,
                &mut game.rules,
                combat_of(&mut game.combat_hooks),
            );
        }
        assert_eq!(eng.ent(1).expect("player").deadflag, 0, "alive again");

        let second_at = dead_at + 4.5;
        eng.set_time(second_at);
        game.client_kill(&mut eng, 1);
        let dead_again = play_death_from(&mut game, &mut eng, second_at);
        eng.set_time(dead_again + 3.1);
        game.think(&mut eng, 1);
        assert_eq!(corpses(&eng), 2, "a second ClCorpse");
    }

    /// PlayerDeathThink's button wait. A dead T with no spawn this round (num_spawns 0) stays
    /// DEAD_DEAD while a button is held. With the buttons up the next think makes it
    /// DEAD_RESPAWNABLE, and the think after spawns it (deadflag DEAD_NO, button 0, and nextthink
    /// -1). IN_SCORE is not a held button, so holding it alone does not stop the respawn. No CT is
    /// on the server, so the round-time check of FPlayerCanRespawn does not apply.
    #[test]
    fn a_dead_player_respawns_after_its_buttons_are_up() {
        const IN_ATTACK: i32 = 1 << 0;
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        spawned_player(&mut game, &mut eng);
        game.players.get_mut(&1).expect("player").num_spawns = 0;
        game.client_kill(&mut eng, 1);
        eng.ent_mut(1).expect("player").button = IN_ATTACK;
        let dead_at = play_death_until_dead(&mut game, &mut eng);
        for step in 1..=3 {
            eng.set_time(dead_at + 0.1 * step as f32);
            game.player_pre_think(&mut eng, 1);
            assert_eq!(
                eng.ent(1).expect("player").deadflag,
                2,
                "a held button keeps DEAD_DEAD"
            );
        }

        eng.ent_mut(1).expect("player").button = crate::consts::IN_SCORE;
        eng.set_time(dead_at + 0.4);
        game.player_pre_think(&mut eng, 1);
        assert_eq!(
            eng.ent(1).expect("player").deadflag,
            3,
            "DEAD_RESPAWNABLE once the buttons are up"
        );
        // The respawn is the entity think: PreThink leaves a DEAD_RESPAWNABLE player to it.
        eng.set_time(dead_at + 0.5);
        game.think(&mut eng, 1);
        let v = eng.ent(1).expect("player");
        assert_eq!(v.deadflag, 0, "spawned");
        assert_eq!(v.button, 0, "button cleared by the respawn");
        assert_eq!(v.nextthink, -1.0, "think cleared by the respawn");
    }

    /// CBasePlayer::Spawn writes the entity fields of a live player: classname "player", takedamage
    /// DAMAGE_AIM (2), solid SOLID_SLIDEBOX (3), movetype MOVETYPE_WALK (3), health and max_health
    /// 100, dmg 2, friction and gravity 1, and the flags keep only FL_CLIENT (FL_ONGROUND and
    /// FL_SPECTATOR are dropped).
    #[test]
    fn spawn_sets_the_original_entity_fields() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        spawned_player(&mut game, &mut eng);
        let v = eng.ent(1).expect("player");
        assert_eq!(v.classname, "player");
        assert_eq!(v.takedamage, 2, "DAMAGE_AIM");
        assert_eq!(v.solid, 3, "SOLID_SLIDEBOX");
        assert_eq!(v.movetype, 3, "MOVETYPE_WALK");
        assert_eq!(v.health, 100.0);
        assert_eq!(v.max_health, 100.0);
        assert_eq!(v.dmg, 2.0);
        assert_eq!(v.friction, 1.0);
        assert_eq!(v.gravity, 1.0);
        assert_eq!(v.flags & (1 << 9), 0, "FL_ONGROUND is dropped");
        assert_eq!(v.flags & (1 << 26), 0, "FL_SPECTATOR is dropped");
    }

    /// `pev->flags &= FL_PROXY` keeps the proxy bit, FL_PROXY = 1 << 20.
    #[test]
    fn spawn_keeps_the_proxy_flag() {
        const FL_PROXY: u32 = 1 << 20;
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        at_appearance_menu(&mut game, &mut eng, "jointeam 5");
        eng.ent_mut(1).expect("player").flags |= FL_PROXY;
        assert!(game.client_command(&mut eng, 1, "joinclass 1"));
        game.player_pre_think(&mut eng, 1);
        let flags = eng.ent(1).expect("player").flags;
        assert_ne!(flags & FL_PROXY, 0, "Spawn keeps FL_PROXY");
        assert_eq!(flags & (1 << 26), 0, "FL_SPECTATOR is dropped");
    }

    /// Spawn gives a new air supply and dmg 2, and clears the drowning state.
    #[test]
    fn a_respawn_resets_the_air_and_the_drowning_state() {
        const IN_ATTACK: i32 = 1 << 0;
        const IN_SCORE: i32 = crate::consts::IN_SCORE;
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        spawned_player(&mut game, &mut eng);
        {
            let v = eng.ent_mut(1).expect("player");
            v.air_finished = 0.0;
            v.dmg = 5.0;
        }
        {
            let p = game.players.get_mut(&1).expect("player");
            p.hud.damage_type |= crate::consts::DMG_DROWN | crate::consts::DMG_DROWNRECOVER;
            p.time_based_damage[crate::consts::ITBD_DROWN_RECOVER] = 3;
            p.drown_damage = 7;
            p.drown_restored = 3;
        }
        game.players.get_mut(&1).expect("player").num_spawns = 0;
        game.client_kill(&mut eng, 1);
        eng.ent_mut(1).expect("player").button = IN_ATTACK;
        let dead_at = play_death_until_dead(&mut game, &mut eng);
        eng.ent_mut(1).expect("player").button = IN_SCORE;
        eng.set_time(dead_at + 0.4);
        game.player_pre_think(&mut eng, 1);
        eng.set_time(dead_at + 0.5);
        game.think(&mut eng, 1);
        assert_eq!(eng.ent(1).expect("player").deadflag, 0, "spawned");

        let v = eng.ent(1).expect("player");
        assert_eq!(
            v.air_finished,
            (dead_at + 0.5) + crate::consts::AIRTIME as f32
        );
        assert_eq!(v.dmg, 2.0);
        let p = &game.players[&1];
        assert_eq!(p.hud.damage_type & crate::consts::DMG_DROWN, 0);
        assert_eq!(p.hud.damage_type & crate::consts::DMG_DROWNRECOVER, 0);
        assert_eq!(p.time_based_damage[crate::consts::ITBD_DROWN_RECOVER], 0);
        assert_eq!(p.drown_damage, 0);
        assert_eq!(p.drown_restored, 0);
    }

    /// Killed sets takedamage to DAMAGE_NO (killed.rs), and the respawn's Spawn sets it back to
    /// DAMAGE_AIM.
    #[test]
    fn a_respawned_player_takes_damage_again() {
        const IN_ATTACK: i32 = 1 << 0;
        const IN_SCORE: i32 = crate::consts::IN_SCORE;
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        spawned_player(&mut game, &mut eng);
        game.players.get_mut(&1).expect("player").num_spawns = 0;
        game.client_kill(&mut eng, 1);
        eng.ent_mut(1).expect("player").button = IN_ATTACK;
        let dead_at = play_death_until_dead(&mut game, &mut eng);
        assert_eq!(
            eng.ent(1).expect("player").takedamage,
            0,
            "DAMAGE_NO when dead"
        );
        eng.ent_mut(1).expect("player").button = IN_SCORE;
        eng.set_time(dead_at + 0.4);
        game.player_pre_think(&mut eng, 1);
        eng.set_time(dead_at + 0.5);
        game.think(&mut eng, 1);
        assert_eq!(eng.ent(1).expect("player").deadflag, 0, "spawned");
        assert_eq!(
            eng.ent(1).expect("player").takedamage,
            2,
            "DAMAGE_AIM again"
        );
    }

    /// The team-kill autokick, with mp_max_teamkills at its 3. The third kill of a teammate sends
    /// `kick #N` with the killer's userid, N being 42 here. With mp_autokick 0 nothing is sent, and
    /// the first two kills send nothing either way.
    #[test]
    fn a_third_team_kill_kicks_the_killer_by_userid() {
        for (autokick, kicked) in [(1.0_f32, true), (0.0, false)] {
            let mut game = Game::default();
            let mut eng = Double::new(8);
            eng.set_time(10.0);
            spawned_player(&mut game, &mut eng);
            game.players.entry(2).or_default().team = Some(player::Team::Terrorist);
            eng.cvar_register("mp_autokick", "0", 0);
            eng.cvar_register("mp_max_teamkills", "3", 0);
            eng.cvar_set_float(gs_hooks::surface::CvarRef::Name("mp_autokick"), autokick);
            eng.user_ids.insert(1, 42);
            for kill in 1..=3 {
                let mut actors = actors::Actors {
                    players: &mut game.players,
                    rules: &mut game.rules,
                    ids: &game.ids,
                    hooks: combat_of(&mut game.combat_hooks),
                };
                combat::killed::killed(
                    &mut game.state,
                    &mut actors,
                    &mut eng,
                    2,
                    None,
                    1,
                    combat::killed::Gib::Never,
                );
                if kill < 3 {
                    assert!(eng.server_cmds.is_empty(), "no kick before the third kill");
                }
            }
            let want: Vec<String> = if kicked {
                vec!["kick #42 \"For killing too many teammates\"\n".to_string()]
            } else {
                Vec::new()
            };
            assert_eq!(eng.server_cmds, want, "mp_autokick {autokick}");
        }
    }

    /// The spectate slot, HandleMenu_ChooseTeam's MENU_SLOT_TEAM_SPECT, in the freeze time. With
    /// allow_spectators a living T is killed, which costs one frag, and the slot gives the frag
    /// back. Then its items go (RemoveAllItems(TRUE) clears pev->weapons) and it is no longer
    /// alive. With allow_spectators 0 the slot sends `slot10` and the T stays alive.
    #[test]
    fn the_spectate_slot_kills_a_living_player_without_a_frag_loss() {
        for (allow, spectate) in [(1.0_f32, true), (0.0, false)] {
            let mut game = Game::default();
            let mut eng = Double::new(8);
            eng.set_time(10.0);
            spawned_player(&mut game, &mut eng);
            // game_init registers allow_spectators, so the value is set, not registered again.
            eng.cvar_set_float(gs_hooks::surface::CvarRef::Name("allow_spectators"), allow);
            assert!(game.rules.freeze_period, "the freeze time");
            let frags = eng.ent(1).expect("player").frags;
            assert!(game.client_command(&mut eng, 1, "jointeam 6"));
            let slot_closed = eng.stuffs.iter().any(|(e, c)| *e == 1 && c == "slot10\n");
            let v = eng.ent(1).expect("player");
            if spectate {
                assert_ne!(v.deadflag, 0, "the slot kills the living player");
                assert_eq!(v.frags, frags, "the kill's frag is given back");
                assert_eq!(v.weapons, 0, "RemoveAllItems(TRUE) clears the weapons");
                assert!(game.players[&1].spectator, "a spectator now");
                assert!(!slot_closed, "no refusal");
            } else {
                assert!(slot_closed, "the refused slot closes the menu");
                assert_eq!(v.deadflag, 0, "still alive");
                assert_eq!(v.frags, frags, "no frag change");
                assert!(!game.players[&1].spectator, "not a spectator");
            }
        }
    }

    /// HandleMenu_ChooseAppearance, and SetClientUserInfoModel: a CT that picks slot 1 is the urban
    /// model, and the userinfo's model is set to it. SetNewPlayerModel gives the edict the model
    /// file of the team, which the spawn keeps. ResetMenu closes the menu.
    #[test]
    fn a_ct_picking_slot_one_gets_the_urban_model() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        // A CT needs an info_player_start: TeamFull refuses a team with no spawn spot.
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 8);
        entity(&mut game, &mut eng, 0, &[("classname", "worldspawn")]);
        entity(
            &mut game,
            &mut eng,
            4,
            &[
                ("classname", "info_player_deathmatch"),
                ("origin", "1088 -1000 224"),
                ("angles", "0 90 0"),
            ],
        );
        entity(
            &mut game,
            &mut eng,
            5,
            &[
                ("classname", "info_player_start"),
                ("origin", "-1200 640 97"),
            ],
        );
        game.client_put_in_server(&mut eng, 1);
        game.player_pre_think(&mut eng, 1);
        game.player_pre_think(&mut eng, 1);
        assert!(game.client_command(&mut eng, 1, "jointeam 2"));
        assert_eq!(
            game.players[&1].team,
            Some(player::Team::CounterTerrorist),
            "jointeam 2 is the CT"
        );
        assert!(
            matches!(game.players[&1].menu, player::Menu::ChooseAppearance),
            "the appearance menu is open"
        );
        eng.key_sets.clear();
        eng.sent.clear();
        assert!(game.client_command(&mut eng, 1, "joinclass 1"));
        let closed = (MsgDest::One(1), game.ids.get(Msg::ShowMenu), vec![0; 5]);
        assert_eq!(eng.sent.first(), Some(&closed));
        let model = |eng: &Double| eng.ent(1).map(|v| (v.model.clone(), v.deadflag));
        let urban = |dead| Some(("models/player/urban/urban.mdl".to_string(), dead));
        assert_eq!(model(&eng), urban(consts::DEAD_DEAD));
        game.player_pre_think(&mut eng, 1);
        assert_eq!(model(&eng), urban(consts::DEAD_NO));
        assert!(
            eng.key_sets
                .iter()
                .any(|(e, k, v)| *e == 1 && k == "model" && v == "urban"),
            "the CT's userinfo model is urban: {:?}",
            eng.key_sets
        );
    }

    /// GiveNamedItem: the weapon edict is created at the player's origin, spawned with
    /// SF_NORESPAWN, and touched by the player, so DefaultTouch adds it. The player gets
    /// WeapPickup, and the default clip fill sends no AmmoPickup because GiveAmmo is given 0.
    #[test]
    fn give_named_item_adds_the_weapon_to_the_player() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        spawned_player(&mut game, &mut eng);
        let item = weapons::inventory::give_named_item(
            &mut game.state,
            &mut eng,
            &game.ids,
            &game.rules,
            &mut game.players,
            1,
            "weapon_usp",
            &Default::default(),
        )
        .expect("an edict is free");
        let v = eng.ent(item).expect("the weapon edict exists");
        assert_eq!(v.movetype, consts::MOVETYPE_FOLLOW);
        assert_eq!(v.solid, 0, "SOLID_NOT");
        assert_eq!(v.effects & consts::EF_NODRAW, consts::EF_NODRAW);
        assert_eq!(v.aiment, Some(1));
        assert_eq!(v.owner, Some(1));
        assert_eq!(v.origin, eng.ent(1).expect("player").origin);
        assert_eq!(
            eng.ent(1).expect("player").weapons & (1 << 16),
            1 << 16,
            "the USP bit is set"
        );
        assert_eq!(game.players[&1].items[2], Some(item));
        let pickup = game.ids.get(player::Msg::WeapPickup);
        assert!(
            eng.sent
                .iter()
                .any(|(dest, kind, body)| *dest == MsgDest::One(1)
                    && *kind == pickup
                    && body == &[16]),
            "WeapPickup 16 goes to client 1: {:?}",
            eng.sent
        );
    }

    /// AddPlayerItem's duplicate path: a second USP adds its ammo to the first one, sends no
    /// WeapPickup, and is killed (SUB_Remove in 0.1 s).
    #[test]
    fn a_second_usp_is_killed_and_adds_only_ammo() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        spawned_player(&mut game, &mut eng);
        let first = weapons::inventory::give_named_item(
            &mut game.state,
            &mut eng,
            &game.ids,
            &game.rules,
            &mut game.players,
            1,
            "weapon_usp",
            &Default::default(),
        )
        .expect("an edict is free");
        eng.sent.clear();
        let second = weapons::inventory::give_named_item(
            &mut game.state,
            &mut eng,
            &game.ids,
            &game.rules,
            &mut game.players,
            1,
            "weapon_usp",
            &Default::default(),
        )
        .expect("an edict is free");
        let pickup = game.ids.get(player::Msg::WeapPickup);
        assert!(
            !eng.sent.iter().any(|(_, kind, _)| *kind == pickup),
            "no second WeapPickup: {:?}",
            eng.sent
        );
        assert_eq!(game.players[&1].items[2], Some(first));
        let now = eng.time();
        assert_eq!(
            game.state.weapons.get(second).map(|w| w.think),
            Some(weapons::base::Think::Remove)
        );
        assert_eq!(eng.ent(second).expect("edict").nextthink, now + 0.1);
        // Kill cleared the copy's touch, so touching it again before it goes adds nothing.
        let ammo = game.players[&1].ammo;
        game.touch(&mut eng, second, 1);
        assert_eq!(
            game.players[&1].ammo, ammo,
            "a killed copy gives no more ammo"
        );
        eng.set_time(now + 0.2);
        game.think(&mut eng, second);
        assert!(eng.removed.contains(&second), "the second USP is removed");
        assert!(!eng.removed.contains(&first));
    }

    /// SendAmmoUpdate: an AmmoX goes out only for a slot whose count changed.
    #[test]
    fn send_ammo_update_sends_only_changed_slots() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        spawned_player(&mut game, &mut eng);
        let player = game.players.get_mut(&1).expect("player");
        player.ammo[3] = 42;
        let ammo_x = game.ids.get(player::Msg::AmmoX);
        weapons::ammo::send_ammo_update(&mut eng, &game.ids, 1, player);
        assert_eq!(
            eng.sent,
            vec![(MsgDest::One(1), ammo_x, vec![3, 42])],
            "one AmmoX for the changed slot"
        );
        eng.sent.clear();
        weapons::ammo::send_ammo_update(&mut eng, &game.ids, 1, player);
        assert_eq!(eng.sent, vec![], "nothing changed since the last update");
    }

    /// RemoveAllItems: every item is dropped (SUB_Remove in 0.1 s), the weapon bits go except the
    /// suit's, and CurWeapon 0 is sent. remove_suit clears the suit too.
    #[test]
    fn remove_all_items_drops_the_items_and_keeps_the_suit_bit() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        spawned_player(&mut game, &mut eng);
        let item = weapons::inventory::give_named_item(
            &mut game.state,
            &mut eng,
            &game.ids,
            &game.rules,
            &mut game.players,
            1,
            "weapon_usp",
            &Default::default(),
        )
        .expect("an edict is free");
        if let Some(v) = eng.ent_mut(1) {
            v.weapons |= 1 << 31;
        }
        eng.sent.clear();
        let (state, mut actors) = game.split();
        weapons::inventory::remove_all_items(state, &mut actors, &mut eng, 1, false);
        assert!(game.players[&1].items.iter().all(Option::is_none));
        let weapons_bits = eng.ent(1).expect("player").weapons;
        assert_eq!(weapons_bits, 1 << 31, "only the suit bit is left");
        let cur = game.ids.get(player::Msg::CurWeapon);
        assert!(
            eng.sent
                .iter()
                .any(|(_, kind, body)| *kind == cur && body == &[0, 0, 0]),
            "CurWeapon 0 is sent: {:?}",
            eng.sent
        );
        let now = eng.time();
        eng.set_time(now + 0.2);
        game.think(&mut eng, item);
        assert!(eng.removed.contains(&item), "the dropped USP is removed");
        let (state, mut actors) = game.split();
        weapons::inventory::remove_all_items(state, &mut actors, &mut eng, 1, true);
        assert_eq!(eng.ent(1).expect("player").weapons, 0, "the suit goes too");
    }

    /// Client 1, spawned with its items removed, is given `names` in order and holds the
    /// last one (SwitchWeapon). Returns the items.
    fn holding(game: &mut Game, eng: &mut Double, names: &[&str]) -> Vec<u16> {
        spawned_player(game, eng);
        let (state, mut actors) = game.split();
        weapons::inventory::remove_all_items(state, &mut actors, eng, 1, false);
        let items: Vec<u16> = names
            .iter()
            .map(|name| {
                weapons::inventory::give_named_item(
                    &mut game.state,
                    eng,
                    &game.ids,
                    &game.rules,
                    &mut game.players,
                    1,
                    name,
                    &Default::default(),
                )
                .expect("an edict is free")
            })
            .collect();
        let last = *items.last().expect("one item");
        let player = game.players.get_mut(&1).expect("player");
        assert!(weapons::inventory::switch_weapon(
            &mut game.state,
            eng,
            &game.rules,
            1,
            player,
            last,
            &Default::default()
        ));
        eng.sent.clear();
        items
    }

    /// Sets client 1's reserve of the ammo `name`.
    fn set_ammo(game: &mut Game, name: &str, count: i32) {
        let index = game.state.registry.ammo_index(Some(name)) as usize;
        game.players.get_mut(&1).expect("player").ammo[index] = count;
    }

    /// A dead player's PackDeadPlayerItems ends in RemoveAllItems(TRUE), which holsters the active
    /// item through its own Holster while it is still active: the knife sets m_flNextAttack to
    /// UTIL_WeaponTimeBase + 0.5, over the 0.75 of its Deploy.
    #[test]
    fn a_dead_player_holding_the_knife_holsters_it() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        holding(&mut game, &mut eng, &["weapon_knife"]);
        assert_eq!(game.players[&1].next_attack, 0.75);
        let (state, mut actors) = game.split();
        weaponbox::pack_dead_player_items(state, &mut actors, &mut eng, 1);
        assert_eq!(game.players[&1].next_attack, 0.5);
        assert_eq!(game.players[&1].active, None);
    }

    /// The HE grenade's Holster runs from RemoveAllItems: the next attack is 0.5, and with no
    /// grenade left the item destroys itself (DestroyItem) before the item loop, which then has
    /// nothing in that slot.
    #[test]
    fn remove_all_items_holsters_a_grenade() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let items = holding(&mut game, &mut eng, &["weapon_hegrenade"]);
        set_ammo(&mut game, "HEGrenade", 0);
        let (state, mut actors) = game.split();
        weapons::inventory::remove_all_items(state, &mut actors, &mut eng, 1, true);
        assert_eq!(game.players[&1].next_attack, 0.5);
        assert!(game.players[&1].items.iter().all(Option::is_none));
        let now = eng.time();
        eng.set_time(now + 0.2);
        game.think(&mut eng, items[0]);
        assert!(eng.removed.contains(&items[0]), "the grenade is removed");
    }

    /// SwitchWeapon refuses an item that cannot deploy: a HE grenade with no ammo. The knife stays
    /// in hand.
    #[test]
    fn switch_weapon_refuses_a_grenade_with_no_ammo() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let items = holding(&mut game, &mut eng, &["weapon_hegrenade", "weapon_knife"]);
        set_ammo(&mut game, "HEGrenade", 0);
        let player = game.players.get_mut(&1).expect("player");
        assert!(!weapons::inventory::switch_weapon(
            &mut game.state,
            &mut eng,
            &game.rules,
            1,
            player,
            items[0],
            &Default::default()
        ));
        assert_eq!(game.players[&1].active, Some(items[1]));
        assert!(eng.sent.is_empty(), "no holster, no deploy: {:?}", eng.sent);
    }

    /// GetNextBestWeapon takes the heaviest other item that can deploy: a HE grenade with no ammo
    /// (weight 2) is passed over for the knife (weight 0), and with ammo it is taken.
    #[test]
    fn next_best_weapon_skips_a_grenade_with_no_ammo() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let items = holding(
            &mut game,
            &mut eng,
            &["weapon_knife", "weapon_hegrenade", "weapon_usp"],
        );
        let (knife, grenade, usp) = (items[0], items[1], items[2]);
        set_ammo(&mut game, "HEGrenade", 0);
        let player = game.players.get_mut(&1).expect("player");
        assert!(weaponbox::get_next_best_weapon(
            &mut game.state,
            &mut eng,
            &game.rules,
            1,
            player,
            usp,
            &Default::default()
        ));
        assert_eq!(player.active, Some(knife));
        set_ammo(&mut game, "HEGrenade", 1);
        let player = game.players.get_mut(&1).expect("player");
        assert!(weaponbox::get_next_best_weapon(
            &mut game.state,
            &mut eng,
            &game.rules,
            1,
            player,
            usp,
            &Default::default()
        ));
        assert_eq!(player.active, Some(grenade));
    }

    /// GiveDefaultItems for a CT: the knife, then the USP, which is the item in hand, and 24 of
    /// 45acp in reserve. ResetMaxSpeed takes the USP's 250.
    #[test]
    fn give_default_items_equips_a_ct_with_the_knife_and_the_usp() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        spawned_player(&mut game, &mut eng);
        let (state, mut actors) = game.split();
        weapons::inventory::give_default_items(
            state,
            &mut actors,
            &mut eng,
            1,
            Some(player::Team::CounterTerrorist),
        );
        let held = &game.players[&1];
        let usp = held.active.expect("the USP is in hand");
        let knife = held.items.iter().flatten().copied().find(|&i| i != usp);
        assert!(knife.is_some(), "the knife is held too");
        assert_eq!(
            game.state.weapons.get(usp).map(|w| w.id),
            Some(weapons::WeaponId::Usp)
        );
        assert_eq!(held.active_max_speed, Some(250.0));
        let ammo = game.state.registry.ammo_index(Some("45ACP"));
        assert_eq!(held.ammo[ammo as usize], 24, "24 of 45acp in reserve");
    }

    /// GiveDefaultItems for a T: the knife, then the Glock 18 in hand, and 40 of 9mm in reserve.
    #[test]
    fn give_default_items_equips_a_t_with_the_knife_and_the_glock18() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        spawned_player(&mut game, &mut eng);
        let (state, mut actors) = game.split();
        weapons::inventory::give_default_items(
            state,
            &mut actors,
            &mut eng,
            1,
            Some(player::Team::Terrorist),
        );
        let held = &game.players[&1];
        let glock = held.active.expect("the Glock 18 is in hand");
        assert_eq!(
            game.state.weapons.get(glock).map(|w| w.id),
            Some(weapons::WeaponId::Glock18)
        );
        let ammo = game.state.registry.ammo_index(Some("9mm"));
        assert_eq!(held.ammo[ammo as usize], 40, "40 of 9mm in reserve");
    }

    /// OnSpawnEquip gives the defaults only to a player that was not killed, so a player who is
    /// still alive keeps exactly the items it holds.
    #[test]
    fn on_spawn_equip_leaves_a_living_players_items_alone() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        spawned_player(&mut game, &mut eng);
        let before = game.players[&1].items;
        game.players.get_mut(&1).expect("player").not_killed = true;
        let (state, mut actors) = game.split();
        weapons::inventory::on_spawn_equip(state, &mut actors, &mut eng, 1);
        assert_eq!(game.players[&1].items, before);
    }

    /// The ids of the weapons client 1 holds, sorted.
    fn held_ids(game: &Game) -> Vec<weapons::WeaponId> {
        let mut ids: Vec<_> = game.players[&1]
            .items
            .iter()
            .flatten()
            .filter_map(|&e| game.state.weapons.get(e).map(|w| w.id))
            .collect();
        ids.sort_by_key(|&id| id as i32);
        ids
    }

    /// OnSpawnEquip touches each game_player_equip (CGamePlayerEquip::Touch), and one found means
    /// no default items.
    #[test]
    fn game_player_equip_gives_its_items_on_spawn_instead_of_the_defaults() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let keys = [("classname", "game_player_equip"), ("weapon_ak47", "1")];
        equip_entity(&mut game, &mut eng, &keys);
        spawned_player(&mut game, &mut eng);
        assert_eq!(held_ids(&game), vec![weapons::WeaponId::Ak47]);
    }

    /// An item that the player cannot take does not stay on the map.
    #[test]
    fn game_player_equip_leaves_no_refused_item() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let keys = [
            ("classname", "game_player_equip"),
            ("weapon_ak47", "1"),
            ("weapon_hegrenade", "2"),
        ];
        equip_entity(&mut game, &mut eng, &keys);
        spawned_player(&mut game, &mut eng);
        assert_eq!(
            held_ids(&game),
            vec![weapons::WeaponId::HeGrenade, weapons::WeaponId::Ak47]
        );
        let loose = (1..64).filter(|&e| {
            eng.ent(e)
                .is_some_and(|v| v.classname == "weapon_hegrenade" && v.owner.is_none())
                && !eng.marked_for_removal(e)
                && !eng.removed.contains(&e)
        });
        assert_eq!(loose.count(), 0);
    }

    /// CGamePlayerEquip::Use equips the activator, here from a FireTargets that runs it at once.
    /// SF_PLAYEREQUIP_USEONLY keeps it out of the spawn, which gives the default items, and
    /// SF_PLAYEREQUIP_REMOVEWEAPONS takes the held items first.
    #[test]
    fn game_player_equip_gives_its_items_on_use() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let keys = [
            ("classname", "game_player_equip"),
            ("targetname", "eq"),
            ("spawnflags", "3"),
            ("weapon_ak47", "1"),
            ("weapon_knife", "1"),
        ];
        equip_entity(&mut game, &mut eng, &keys);
        spawned_player(&mut game, &mut eng);
        assert_eq!(
            held_ids(&game),
            vec![weapons::WeaponId::Glock18, weapons::WeaponId::Knife]
        );
        let (state, mut actors) = game.split();
        fire::fire_targets(
            state,
            &mut actors,
            &mut eng,
            "eq",
            Some(1),
            None,
            kind::UseType::Toggle,
        );
        assert_eq!(
            held_ids(&game),
            vec![weapons::WeaponId::Ak47, weapons::WeaponId::Knife]
        );
    }

    /// CStripWeapons::Use reached by FireTargets strips the player activator of its items, inside
    /// the fire.
    #[test]
    fn a_fired_player_weaponstrip_strips_its_player_activator() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        spawned_player(&mut game, &mut eng);
        assert!(!held_ids(&game).is_empty(), "the default items");
        eng.ent_mut(20).expect("edict 20").classname = "player_weaponstrip".into();
        entity(
            &mut game,
            &mut eng,
            20,
            &[("classname", "player_weaponstrip"), ("targetname", "strip")],
        );
        let (state, mut actors) = game.split();
        fire::fire_targets(
            state,
            &mut actors,
            &mut eng,
            "strip",
            Some(1),
            None,
            kind::UseType::Toggle,
        );
        assert_eq!(held_ids(&game), vec![]);
    }

    /// A player_weaponstrip with `keys`, used by the player 1.
    fn strip_with(game: &mut Game, eng: &mut Double, keys: &[(&str, &str)]) {
        eng.ent_mut(20).expect("edict 20").classname = "player_weaponstrip".into();
        let mut all = vec![("classname", "player_weaponstrip"), ("targetname", "strip")];
        all.extend_from_slice(keys);
        entity(game, eng, 20, &all);
        let (state, mut actors) = game.split();
        let toggle = kind::UseType::Toggle;
        fire::fire_targets(state, &mut actors, eng, "strip", Some(1), None, toggle);
    }

    /// The keys of a player_weaponstrip name the slots it leaves alone. The rest goes: the knife,
    /// both grenades of a kind, the suit's armor and the shield, whose owner draws the pistol he
    /// keeps once more.
    #[test]
    fn a_player_weaponstrip_leaves_the_slots_its_keys_name() {
        let mut game = Game::default();
        let mut eng = Double::new(40);
        let (usp, _) = ct_with_usp_and_knife(&mut game, &mut eng);
        let (state, actors) = game.split();
        let (ids, rules) = (actors.ids, &*actors.rules);
        let players = &mut *actors.players;
        let name = "weapon_hegrenade";
        weapons::inventory::give_named_item(
            state,
            &mut eng,
            ids,
            rules,
            players,
            1,
            name,
            &Default::default(),
        );
        let player = actors.players.get_mut(&1).expect("player");
        let grenades = state.registry.ammo_index(Some("HEGrenade"));
        player.ammo[grenades as usize] = 2;
        player.owns_shield = true;
        player.kevlar = player::ArmorType::VestHelm;
        eng.ent_mut(1).expect("player").armorvalue = 100.0;
        assert_eq!(held_ids(&game).len(), 3);
        eng.sent.clear();
        strip_with(&mut game, &mut eng, &[("secondary", "1"), ("knife", "0")]);
        assert_eq!(held_ids(&game), vec![weapons::WeaponId::Usp]);
        let player = &game.players[&1];
        assert_eq!((player.active, player.owns_shield), (Some(usp), false));
        assert_eq!(player.kevlar, player::ArmorType::None);
        let v = eng.ent(1).expect("player");
        assert_eq!(v.armorvalue, 0.0);
        assert!(v.viewmodel.contains("v_usp"), "{}", v.viewmodel);
        let armor = game.ids.get(player::Msg::ArmorType);
        let told = eng.sent.iter().filter(|(_, kind, _)| *kind == armor);
        assert_eq!(told.map(|m| m.2.clone()).collect::<Vec<_>>(), vec![vec![0]]);
    }

    /// The `special` key takes one item by its name, whatever its slot's key.
    #[test]
    fn a_player_weaponstrip_takes_its_special_item() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let (_, knife) = ct_with_usp_and_knife(&mut game, &mut eng);
        let keep = ["primary", "secondary", "knife", "grenade", "bomb", "items"];
        let mut keys: Vec<_> = keep.iter().map(|&key| (key, "1")).collect();
        keys.push(("special", "weapon_usp"));
        strip_with(&mut game, &mut eng, &keys);
        assert_eq!(held_ids(&game), vec![weapons::WeaponId::Knife]);
        assert_eq!(game.players[&1].active, Some(knife));
    }

    /// A game_player_equip at edict 20, with the classname the engine sets before the keys.
    fn equip_entity(game: &mut Game, eng: &mut Double, keys: &[(&str, &str)]) {
        eng.ent_mut(20).expect("edict 20").classname = "game_player_equip".into();
        entity(game, eng, 20, keys);
    }

    /// Spawn leaves m_flNextAttack at 0.75, which holds ItemPostFrame and so the impulse. The
    /// impulse tests hold no weapon to wait for, so they clear it.
    fn clear_next_attack(game: &mut Game) {
        game.players.get_mut(&1).expect("player").next_attack = 0.0;
    }

    /// The CT's default items, the USP in hand and the knife held: returns (usp, knife).
    fn ct_with_usp_and_knife(game: &mut Game, eng: &mut Double) -> (u16, u16) {
        spawned_player(game, eng);
        let (state, mut actors) = game.split();
        weapons::inventory::give_default_items(
            state,
            &mut actors,
            eng,
            1,
            Some(player::Team::CounterTerrorist),
        );
        let usp = game.players[&1].active.expect("the USP is in hand");
        let knife = game.players[&1]
            .items
            .iter()
            .flatten()
            .copied()
            .find(|&i| i != usp)
            .expect("the knife is held");
        (usp, knife)
    }

    /// `use NAME` and `weapon_NAME` select the held item, as SelectItem does: the active item is
    /// holstered, becomes the last, and the new one is active. A `use` of the item in hand, or of a
    /// name not held, changes nothing.
    #[test]
    fn weapon_and_use_commands_select_a_held_item() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let (usp, knife) = ct_with_usp_and_knife(&mut game, &mut eng);
        assert!(game.client_command(&mut eng, 1, "weapon_knife"));
        assert_eq!(game.players[&1].active, Some(knife));
        assert_eq!(game.players[&1].last, Some(usp));
        assert!(game.client_command(&mut eng, 1, "use weapon_knife"));
        assert_eq!(game.players[&1].last, Some(usp));
        assert!(game.client_command(&mut eng, 1, "use weapon_nothing"));
        assert_eq!(game.players[&1].active, Some(knife));
        assert!(game.client_command(&mut eng, 1, "use weapon_usp"));
        assert_eq!(game.players[&1].active, Some(usp));
        assert_eq!(game.players[&1].last, Some(knife));
    }

    /// `lastinv` swaps the active item with the last one (SelectLastItem), so a second `lastinv`
    /// swaps back.
    #[test]
    fn lastinv_swaps_the_active_item_with_the_last() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let (usp, knife) = ct_with_usp_and_knife(&mut game, &mut eng);
        assert!(game.client_command(&mut eng, 1, "weapon_knife"));
        assert!(game.client_command(&mut eng, 1, "lastinv"));
        assert_eq!(game.players[&1].active, Some(usp));
        assert_eq!(game.players[&1].last, Some(knife));
        assert!(game.client_command(&mut eng, 1, "lastinv"));
        assert_eq!(game.players[&1].active, Some(knife));
    }

    /// Impulse 100 toggles the flashlight (ImpulseCommands). Turning it on needs mp_flashlight and
    /// the suit bit of pev->weapons. It plays items/flashlight1.wav on CHAN_ITEM, sets EF_DIMLIGHT,
    /// and sends Flashlight(1, battery); turning it off clears the glow and sends Flashlight(0,
    /// battery).
    #[test]
    fn impulse_100_toggles_the_flashlight_with_mp_flashlight_and_the_suit() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        eng.set_time(10.0);
        eng.cvar_register("mp_flashlight", "1", 0);
        spawned_player(&mut game, &mut eng);
        eng.ent_mut(1).expect("player").weapons |= (1u32 << 31) as i32;
        let flashlight = game.ids.get(Msg::Flashlight);
        let bodies = |eng: &Double| -> Vec<Vec<u8>> {
            eng.sent
                .iter()
                .filter(|(_, k, _)| *k == flashlight)
                .map(|(_, _, b)| b.clone())
                .collect()
        };

        clear_next_attack(&mut game);
        eng.ent_mut(1).expect("player").impulse = 100;
        game.player_post_think(&mut eng, 1);
        assert_eq!(eng.ent(1).map(|v| v.effects & 8), Some(8));
        assert!(eng.sounds.iter().any(|s| s.0 == 1
            && s.1 == crate::consts::CHAN_ITEM
            && s.2 == "items/flashlight1.wav"));
        // Spawn sets the battery to 99 with a charge due, and the PreThinks that follow charge it
        // to full before the impulse.
        assert_eq!(bodies(&eng), vec![vec![1, 100]]);

        eng.sent.clear();
        clear_next_attack(&mut game);
        eng.ent_mut(1).expect("player").impulse = 100;
        game.player_post_think(&mut eng, 1);
        assert_eq!(eng.ent(1).map(|v| v.effects & 8), Some(0));
        assert_eq!(bodies(&eng), vec![vec![0, 100]]);
    }

    /// With mp_flashlight 0 the impulse does nothing: FAllowFlashlight is false.
    #[test]
    fn impulse_100_does_nothing_while_mp_flashlight_is_off() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        eng.set_time(10.0);
        spawned_player(&mut game, &mut eng);
        eng.cvar_register("mp_flashlight", "0", 0);
        eng.ent_mut(1).expect("player").weapons |= (1u32 << 31) as i32;
        clear_next_attack(&mut game);
        eng.ent_mut(1).expect("player").impulse = 100;
        game.player_post_think(&mut eng, 1);
        assert_eq!(eng.ent(1).map(|v| v.effects & 8), Some(0));
        assert_eq!(eng.ent(1).map(|v| v.impulse), Some(0));
    }

    /// A lit flashlight drains one unit per FLASH_DRAIN_TIME (UpdateClientData) and turns itself
    /// off at 0, sending FlashBat each time.
    #[test]
    fn a_lit_flashlight_drains_its_battery_and_turns_off_at_zero() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        eng.set_time(10.0);
        eng.cvar_register("mp_flashlight", "1", 0);
        spawned_player(&mut game, &mut eng);
        eng.ent_mut(1).expect("player").weapons |= (1u32 << 31) as i32;
        clear_next_attack(&mut game);
        eng.ent_mut(1).expect("player").impulse = 100;
        game.player_post_think(&mut eng, 1);
        game.players.get_mut(&1).expect("player").hud.flash_battery = 2;
        eng.sent.clear();

        eng.set_time(11.3);
        game.player_pre_think(&mut eng, 1);
        assert_eq!(game.players[&1].hud.flash_battery, 1);
        assert_eq!(eng.ent(1).map(|v| v.effects & 8), Some(8));

        eng.set_time(12.6);
        game.player_pre_think(&mut eng, 1);
        assert_eq!(game.players[&1].hud.flash_battery, 0);
        assert_eq!(eng.ent(1).map(|v| v.effects & 8), Some(0));

        let flash_bat = game.ids.get(Msg::FlashBat);
        let flashlight = game.ids.get(Msg::Flashlight);
        let of = |kind: u8| -> Vec<Vec<u8>> {
            eng.sent
                .iter()
                .filter(|(_, k, _)| *k == kind)
                .map(|(_, _, b)| b.clone())
                .collect()
        };
        assert_eq!(of(flash_bat), vec![vec![1], vec![0]]);
        assert_eq!(of(flashlight), vec![vec![0, 0]]);
    }

    /// Impulse 201 throws a spray can where the eye trace hits, once decalfrequency has passed
    /// (ImpulseCommands). The can (CSprayCan::Spawn) starts at the owner's eyes and plays
    /// player/sprayer.wav on CHAN_VOICE. Its think (CSprayCan::Think) paints Lambda6 at the trace's
    /// end, a TE_WORLDDECAL with index 7, and removes itself.
    #[test]
    fn impulse_201_throws_a_spray_can_that_paints_and_removes_itself() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        eng.set_time(10.0);
        spawned_player(&mut game, &mut eng);
        game.state.decals.0[crate::decal::Decal::Lambda6 as usize] = 7;
        eng.trace_blocks.push(crate::double::TraceBlock {
            end: None,
            hit: 0,
            fraction: 0.5,
            hitgroup: 0,
            normal: [0.0; 3],
            texture: None,
        });
        let cans = |game: &Game| {
            (2..32u16)
                .filter(|&e| matches!(game.state.kind(e), Some(Kind::SprayCan)))
                .collect::<Vec<u16>>()
        };

        clear_next_attack(&mut game);
        eng.ent_mut(1).expect("player").impulse = 201;
        game.player_post_think(&mut eng, 1);
        let can = *cans(&game).first().expect("a spray can");
        let owner = eng.ent(1).expect("player");
        let eyes = [0, 1, 2].map(|i| owner.origin[i] + owner.view_ofs[i]);
        assert_eq!(eng.ent(can).map(|v| v.origin), Some(eyes));
        assert!(eng.sounds.iter().any(|s| s.0 == can
            && s.1 == crate::consts::CHAN_VOICE
            && s.2 == "player/sprayer.wav"));
        assert_eq!(game.players[&1].next_decal_time, 40.0);

        // Before decalfrequency (30 seconds) has passed, a second spray throws nothing.
        eng.set_time(10.5);
        clear_next_attack(&mut game);
        eng.ent_mut(1).expect("player").impulse = 201;
        game.player_post_think(&mut eng, 1);
        assert_eq!(cans(&game).len(), 1);

        eng.sent.clear();
        eng.set_time(10.1);
        game.think(&mut eng, can);
        assert!(eng.marked_for_removal(can));
        let decal = eng
            .sent
            .iter()
            .find(|(_, k, _)| *k == crate::consts::SVC_TEMPENTITY)
            .map(|(_, _, b)| b.clone())
            .expect("a world decal");
        assert_eq!(decal.first(), Some(&116), "TE_WORLDDECAL");
        assert_eq!(decal.len(), 8);
        assert_eq!(decal.last(), Some(&7));
    }

    /// A player in a game with sv_cheats on.
    fn cheater() -> (Game, Double) {
        let mut game = Game::default();
        let mut eng = Double::new(128);
        eng.set_time(10.0);
        spawned_player(&mut game, &mut eng);
        eng.cvar_register("sv_cheats", "1", 0);
        eng.alerts.clear();
        (game, eng)
    }

    /// The player's next frame with `impulse` pressed.
    fn impulse(game: &mut Game, eng: &mut Double, number: i32) {
        clear_next_attack(game);
        eng.ent_mut(1).expect("player").impulse = number;
        game.player_post_think(eng, 1);
    }

    /// Every trace from now on ends at `fraction` on the entity `hit`.
    fn aim_at(eng: &mut Double, hit: u16, fraction: f32) {
        eng.trace_blocks = vec![crate::double::TraceBlock {
            end: None,
            hit,
            fraction,
            hitgroup: 0,
            normal: [0.0; 3],
            texture: Some("CRETE1".into()),
        }];
    }

    fn console(eng: &mut Double) -> String {
        let lines = std::mem::take(&mut eng.alerts).into_iter();
        (lines.filter(|(to, _)| *to == AlertType::Console))
            .map(|(_, text)| text)
            .collect()
    }

    /// Impulse 99 shows and hides the logo, without sv_cheats, also over a map change
    /// (ImpulseCommands).
    #[test]
    fn impulse_99_toggles_the_logo() {
        let (mut game, mut eng) = cheater();
        eng.cvar_set_string(CvarRef::Name("sv_cheats"), "0");
        for on in [1, 0, 1] {
            impulse(&mut game, &mut eng, 99);
            let logo = eng.reg_user_msg("Logo", 1);
            let sent = std::mem::take(&mut eng.sent);
            assert!(sent.contains(&(MsgDest::One(1), logo, vec![on])), "{on}");
        }
        assert_ne!(game.for_next_map(false).state.logo_id, 0);
    }

    /// The cheat impulses that print or give (CheatImpulseCommands).
    #[test]
    fn the_cheat_impulses_101_to_107_and_200() {
        let (mut game, mut eng) = cheater();
        eng.ent_mut(1).expect("player").netname = "Kim".into();
        impulse(&mut game, &mut eng, 101);
        assert_eq!(game.players[&1].account, 16000);
        assert_eq!(console(&mut eng), "Crediting Kim with $16000\n");

        let globals = &mut game.state.global_state;
        globals.entity_add("a", "m1", entity::GlobalState::On);
        globals.entity_add("b", "m2", entity::GlobalState::Dead);
        impulse(&mut game, &mut eng, 104);
        let want = "-- Globals --\nb: m2 (Dead)\na: m1 (On)\n";
        assert_eq!(console(&mut eng), want);

        aim_at(&mut eng, 5, 0.5);
        let v = eng.ent_mut(5).expect("entity");
        v.classname = "func_wall".into();
        v.model = "*3".into();
        impulse(&mut game, &mut eng, 106);
        let want = "Classname: func_wall - TargetName: No Targetname\nModel: *3\n";
        assert_eq!(console(&mut eng), want);
        impulse(&mut game, &mut eng, 107);
        assert_eq!(console(&mut eng), "Texture: CRETE1\n");

        let moves = |eng: &Double| eng.ent(1).map(|v| (v.movetype, v.fuser3));
        impulse(&mut game, &mut eng, 200);
        assert_eq!(moves(&eng), Some((consts::MOVETYPE_NOCLIP, 10.0)));
        impulse(&mut game, &mut eng, 200);
        assert_eq!(moves(&eng), Some((consts::MOVETYPE_WALK, 0.0)));
        assert_eq!(console(&mut eng), "noclip ON\nnoclip OFF\n");
    }

    /// CGlobalState::Restore adds each saved state at the head of the list, and ResetGlobalState
    /// drops them all.
    #[test]
    fn a_saved_game_replaces_the_global_states_and_a_reset_drops_them() {
        let (mut game, mut eng) = cheater();
        game.state
            .global_state
            .entity_add("old", "m0", entity::GlobalState::On);
        game.restore_global_state([("a", "m1", 1), ("b", "m2", 2)]);
        impulse(&mut game, &mut eng, 104);
        assert_eq!(
            console(&mut eng),
            "-- Globals --\nb: m2 (Dead)\na: m1 (On)\n"
        );

        gs_hooks::surface::GameView::reset_global_state(&mut game);
        impulse(&mut game, &mut eng, 104);
        assert_eq!(console(&mut eng), "-- Globals --\n");
    }

    /// Impulse 203 removes what the player looks at at its next think, when it takes damage.
    #[test]
    fn impulse_203_removes_what_takes_damage() {
        let (mut game, mut eng) = cheater();
        aim_at(&mut eng, 5, 0.5);
        for takedamage in [consts::DAMAGE_NO, consts::DAMAGE_YES] {
            eng.ent_mut(5).expect("entity").takedamage = takedamage;
            impulse(&mut game, &mut eng, 203);
            game.think(&mut eng, 5);
            let gone = eng.removed.contains(&5);
            assert_eq!(gone, takedamage == consts::DAMAGE_YES);
        }

        // A button that moves first has another think by then.
        aim_at(&mut eng, 6, 0.5);
        eng.ent_mut(6).expect("entity").takedamage = consts::DAMAGE_YES;
        impulse(&mut game, &mut eng, 203);
        toggle::set_think(&mut game.state, 6, None);
        game.think(&mut eng, 6);
        assert!(!eng.removed.contains(&6));
    }

    /// Impulse 202 leaves a CBloodSplat that paints one blood decal and goes, and 204 throws 150
    /// traces of blood around the player.
    #[test]
    fn impulses_202_and_204_paint_blood() {
        let (mut game, mut eng) = cheater();
        game.state.decals.0.fill(9);
        eng.cvar_register("violence_hblood", "1", 0);
        aim_at(&mut eng, 0, 0.5);
        impulse(&mut game, &mut eng, 202);
        let splat = (2..128)
            .find(|&e| matches!(game.state.kind(e), Some(Kind::BloodSplat)))
            .expect("a blood splat");
        eng.sent.clear();
        let decals = |eng: &Double| (eng.sent.iter()).filter(|(_, _, b)| b[0] == 116).count();
        game.think(&mut eng, splat);
        assert_eq!(decals(&eng), 1);
        game.think(&mut eng, splat);
        assert!(eng.removed.contains(&splat));

        eng.sent.clear();
        impulse(&mut game, &mut eng, 204);
        assert_eq!(decals(&eng), 150);
    }

    /// Impulse 255 gives every weapon with its ammo, and from then on no reserve runs out, the
    /// grenades included. mp_infinite_ammo 2 leaves the grenades out (HandleInfiniteAmmo).
    #[test]
    fn impulse_255_gives_all_weapons_and_infinite_ammo() {
        let (mut game, mut eng) = cheater();
        eng.cvar_set_string(CvarRef::Name("mp_infinite_ammo"), "2");
        let (state, actors) = game.split();
        let flash = weapons::inventory::give_named_item_ex(
            state,
            &mut eng,
            actors.ids,
            actors.rules,
            actors.players,
            1,
            "weapon_flashbang",
            &Default::default(),
        );
        let flash = flash.and_then(|e| game.state.weapons.get(e));
        let ammo = flash.expect("a flashbang").primary_ammo as usize;
        // The reserve after a frame with the flashbang in hand.
        let reserve = |game: &mut Game, eng: &mut Double| {
            let (state, actors) = game.split();
            let (players, rules) = (actors.players, &*actors.rules);
            weapons::select::select_item(
                state,
                players,
                rules,
                eng,
                1,
                "weapon_flashbang",
                &Default::default(),
            );
            impulse(game, eng, 0);
            game.players[&1].ammo[ammo]
        };
        assert_eq!(reserve(&mut game, &mut eng), 1);

        impulse(&mut game, &mut eng, 255);
        let weapons = eng.ent(1).expect("player").weapons;
        for id in WeaponId::ALL.into_iter().skip(1) {
            let skipped = matches!(id, WeaponId::Glock | WeaponId::C4);
            let own = matches!(id, WeaponId::Knife | WeaponId::Glock18);
            assert!(own || (weapons & (1 << id as u8) != 0) != skipped, "{id:?}");
        }
        game.players.get_mut(&1).expect("player").ammo[ammo] = 1;
        assert_eq!(reserve(&mut game, &mut eng), 2);
    }

    /// A spray whose eye trace reaches fraction 1 hits nothing: no can, and the timer keeps
    /// its value.
    #[test]
    fn impulse_201_with_nothing_in_reach_throws_nothing() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        eng.set_time(10.0);
        spawned_player(&mut game, &mut eng);
        let before = game.players[&1].next_decal_time;
        clear_next_attack(&mut game);
        eng.ent_mut(1).expect("player").impulse = 201;
        game.player_post_think(&mut eng, 1);
        assert!(!(2..32u16).any(|e| matches!(game.state.kind(e), Some(Kind::SprayCan))));
        assert_eq!(game.players[&1].next_decal_time, before);
    }

    /// Client 1 holds a USP that has been drawn: the Deploy has run, so next_attack is 0.75
    /// (DefaultDeploy), and the weapon's idle timer is 1.5.
    fn held_usp(game: &mut Game, eng: &mut Double) -> u16 {
        spawned_player(game, eng);
        let item = weapons::inventory::give_named_item(
            &mut game.state,
            eng,
            &game.ids,
            &game.rules,
            &mut game.players,
            1,
            "weapon_usp",
            &Default::default(),
        )
        .expect("an edict is free");
        let player = game.players.get_mut(&1).expect("player");
        weapons::inventory::switch_weapon(
            &mut game.state,
            eng,
            &game.rules,
            1,
            player,
            item,
            &Default::default(),
        );
        eng.sent.clear();
        item
    }

    /// PostThink's CLIENT_WEAPONS timers: the owner's next attack and the weapon's idle timer count
    /// down by the frame time and clamp at -0.001.
    #[test]
    fn held_weapon_timers_count_down_and_clamp() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = held_usp(&mut game, &mut eng);
        assert_eq!(game.players[&1].next_attack, 0.75);
        assert_eq!(
            game.state.weapons.get(item).expect("row").time_weapon_idle,
            1.5
        );

        eng.frametime = 0.01;
        for _ in 0..151 {
            game.player_post_think(&mut eng, 1);
        }
        assert_eq!(game.players[&1].next_attack, -0.001);
        assert_eq!(
            game.state.weapons.get(item).expect("row").time_weapon_idle,
            -0.001
        );
    }

    /// The next primary attack of a weapon counts down to -1.0 and stays there (the predicted
    /// timers of PostThink).
    #[test]
    fn next_primary_attack_clamps_at_minus_one() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = held_usp(&mut game, &mut eng);
        game.state
            .weapons
            .get_mut(item)
            .expect("row")
            .next_primary_attack = -0.5;
        eng.frametime = 0.3;
        game.player_post_think(&mut eng, 1);
        game.player_post_think(&mut eng, 1);
        assert_eq!(
            game.state
                .weapons
                .get(item)
                .expect("row")
                .next_primary_attack,
            -1.0
        );
        game.player_post_think(&mut eng, 1);
        assert_eq!(
            game.state
                .weapons
                .get(item)
                .expect("row")
                .next_primary_attack,
            -1.0
        );
    }

    /// PreThink's button bits with PostThink's store of m_afButtonLast: IN_ATTACK pressed on one
    /// frame is pressed, then released on the next.
    #[test]
    fn a_button_is_pressed_then_released_across_frames() {
        // IN_ATTACK.
        const IN_ATTACK: i32 = 1 << 0;
        let mut game = Game::default();
        let mut eng = Double::new(8);
        joined_client(&mut game, &mut eng);
        game.player_pre_think(&mut eng, 1);
        game.player_post_think(&mut eng, 1);
        eng.ent_mut(1).expect("client 1").button = IN_ATTACK;
        game.player_pre_think(&mut eng, 1);
        assert_eq!(game.players[&1].button_pressed, IN_ATTACK);
        assert_eq!(game.players[&1].button_released, 0);
        game.player_post_think(&mut eng, 1);
        eng.ent_mut(1).expect("client 1").button = 0;
        game.player_pre_think(&mut eng, 1);
        assert_eq!(game.players[&1].button_pressed, 0);
        assert_eq!(game.players[&1].button_released, IN_ATTACK);
    }

    /// Jump for a player who has just pressed IN_JUMP on the ground, with a func_tracktrain under
    /// it: the train's velocity joins the player's. Movement sets the jump's upward speed so the
    /// train's part of the velocity is what tinyhlds shows. The held button does not jump again.
    #[test]
    fn a_new_jump_on_a_train_adds_the_train_velocity_once() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        joined_client(&mut game, &mut eng);
        // The pending spawn of joinclass runs on this PreThink and sets the flags to FL_CLIENT, so
        // the ground is set after it.
        game.player_pre_think(&mut eng, 1);
        {
            let train = eng.ent_mut(5).expect("entity 5");
            train.classname = "func_tracktrain".to_string();
            train.velocity = [300.0, 0.0, 0.0];
        }
        {
            let v = eng.ent_mut(1).expect("client 1");
            v.flags |= player::FL_ONGROUND;
            v.groundentity = Some(5);
            v.velocity = [10.0, 0.0, 0.0];
            // IN_JUMP.
            v.button = 1 << 1;
        }
        game.player_pre_think(&mut eng, 1);
        assert_eq!(eng.ent(1).expect("client 1").velocity, [310.0, 0.0, 0.0]);
        game.player_post_think(&mut eng, 1);
        game.player_pre_think(&mut eng, 1);
        assert_eq!(eng.ent(1).expect("client 1").velocity, [310.0, 0.0, 0.0]);
    }

    /// Jump: on a conveyor (FL_CONVEYOR) the player's base velocity joins its velocity for the
    /// jump.
    #[test]
    fn a_new_jump_on_a_conveyor_adds_the_base_velocity() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        joined_client(&mut game, &mut eng);
        eng.ent_mut(5).expect("entity 5").flags = crate::consts::FL_CONVEYOR;
        // The pending spawn of joinclass runs on this PreThink and sets the flags to FL_CLIENT, so
        // the ground is set after it.
        game.player_pre_think(&mut eng, 1);
        {
            let v = eng.ent_mut(1).expect("client 1");
            v.flags |= player::FL_ONGROUND;
            v.groundentity = Some(5);
            v.velocity = [10.0, 0.0, 0.0];
            v.basevelocity = [0.0, 50.0, 0.0];
            v.button = 1 << 1;
        }
        game.player_pre_think(&mut eng, 1);
        assert_eq!(eng.ent(1).expect("client 1").velocity, [10.0, 50.0, 0.0]);
    }

    /// The velocity modifier of a player on the ground recovers by 0.01 a frame up to 1.0, and the
    /// velocity is scaled by the new value each frame.
    #[test]
    fn a_slowed_player_recovers_its_velocity_modifier_a_step_a_frame() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        joined_client(&mut game, &mut eng);
        // The frame that finishes the join spawns the player, and Spawn resets the modifier, so the
        // test sets it after that frame.
        game.player_pre_think(&mut eng, 1);
        game.players.get_mut(&1).expect("player").velocity_modifier = 0.5;
        {
            let v = eng.ent_mut(1).expect("client 1");
            v.flags |= player::FL_ONGROUND;
            v.velocity = [100.0, 0.0, 0.0];
        }
        game.player_pre_think(&mut eng, 1);
        let m = game.players[&1].velocity_modifier;
        assert!((m - 0.51).abs() < 1e-6, "one step: {m}");
        assert!((eng.ent(1).expect("client 1").velocity[0] - 51.0).abs() < 1e-3);
        let mut frames = 1;
        while game.players[&1].velocity_modifier < 1.0 {
            game.player_pre_think(&mut eng, 1);
            frames += 1;
            assert!(frames <= 60, "the modifier reaches 1.0 within 60 frames");
        }
        // 0.5 + 50 steps of 0.01 is 1.0; f32 rounding can put it one frame later.
        assert!((50..=51).contains(&frames), "frames: {frames}");
        assert_eq!(game.players[&1].velocity_modifier, 1.0);
        game.player_pre_think(&mut eng, 1);
        assert_eq!(game.players[&1].velocity_modifier, 1.0);
    }

    /// The step of the velocity modifier is a double, and the sum is rounded once: from 0.04 two
    /// roundings end a bit lower.
    #[test]
    fn the_velocity_modifier_grows_by_a_double_step() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        joined_client(&mut game, &mut eng);
        game.player_pre_think(&mut eng, 1);
        game.players.get_mut(&1).expect("player").velocity_modifier = 0.04;
        let v = eng.ent_mut(1).expect("client 1");
        v.flags |= player::FL_ONGROUND;
        v.velocity = [100.0, 0.0, 0.0];
        game.player_pre_think(&mut eng, 1);
        let speed = eng.ent(1).expect("client 1").velocity[0];
        assert_eq!(
            speed.to_bits(),
            (100.0 * f32::from_bits(0x3d4c_cccd)).to_bits()
        );
    }

    /// OnFreeEntPrivateData: an item that is freed while a player holds it leaves the player's
    /// inventory. The player gets the next best weapon, and a grenade takes its ammo along, so that
    /// another one can be bought.
    #[test]
    fn a_freed_item_leaves_the_inventory_of_its_owner() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        spawned_player(&mut game, &mut eng);
        let mut give = |game: &mut Game, class| {
            weapons::inventory::give_named_item(
                &mut game.state,
                &mut eng,
                &game.ids,
                &game.rules,
                &mut game.players,
                1,
                class,
                &Default::default(),
            )
            .expect("an item")
        };
        let ak47 = give(&mut game, "weapon_ak47");
        let grenade = give(&mut game, "weapon_hegrenade");
        assert_eq!(game.players[&1].active, Some(ak47));
        assert!(game.players[&1].ammo.contains(&1));

        game.release_entity_private_data(&mut eng, ak47);
        game.release_entity_private_data(&mut eng, grenade);

        let player = &game.players[&1];
        assert!(player.active.is_some_and(|item| item != ak47));
        assert!(!player.items.contains(&Some(ak47)) && !player.items.contains(&Some(grenade)));
        assert!(!player.ammo.contains(&1), "{:?}", player.ammo);
        let held = eng.ent(1).expect("player").weapons;
        for id in [weapons::WeaponId::Ak47, weapons::WeaponId::HeGrenade] {
            assert_eq!(held & (1 << id as u8), 0);
        }
    }

    /// The reload finish of ItemPostFrame. DefaultReload is called directly; the wait then runs
    /// through PostThink, and the AmmoX of the reserve goes out on the next client update.
    #[test]
    fn a_finished_reload_fills_the_clip_from_the_reserve_and_sends_the_ammo() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = held_usp(&mut game, &mut eng);
        let primary = game.state.weapons.get(item).expect("row").primary_ammo;
        game.state.weapons.get_mut(item).expect("row").clip = 5;
        game.players.get_mut(&1).expect("player").ammo[primary as usize] = 24;
        {
            let mut actors = crate::actors::Actors {
                players: &mut game.players,
                rules: &mut game.rules,
                ids: &game.ids,
                hooks: combat_of(&mut game.combat_hooks),
            };
            assert!(weapons::base::default_reload(
                &mut game.state,
                &mut actors,
                &mut eng,
                1,
                item,
                12,
                0,
                1.0,
            ));
        }
        eng.frametime = 0.25;
        for _ in 0..5 {
            game.player_post_think(&mut eng, 1);
        }
        let row = game.state.weapons.get(item).expect("row");
        assert_eq!(row.clip, 12);
        assert!(!row.in_reload);
        assert_eq!(game.players[&1].ammo[primary as usize], 17);

        eng.sent.clear();
        game.player_pre_think(&mut eng, 1);
        let ammo_x = game.ids.get(player::Msg::AmmoX);
        assert!(
            eng.sent
                .iter()
                .any(|(dest, kind, body)| *dest == MsgDest::One(1)
                    && *kind == ammo_x
                    && body == &[primary as u8, 17]),
            "AmmoX of the reserve goes to client 1: {:?}",
            eng.sent
        );
    }

    /// An empty clip with the attack button down sets m_fFireOnEmpty. The empty click and the
    /// reload that follows are PrimaryAttack's.
    #[test]
    fn an_empty_clip_with_attack_held_sets_fire_on_empty() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = held_usp(&mut game, &mut eng);
        game.state.weapons.get_mut(item).expect("row").clip = 0;
        let player = game.players.get_mut(&1).expect("player");
        player.next_attack = 0.0;
        player.can_shoot = true;
        // IN_ATTACK.
        eng.ent_mut(1).expect("player").button = 1 << 0;
        game.player_post_think(&mut eng, 1);
        assert!(game.state.weapons.get(item).expect("row").fire_on_empty);
    }

    /// PlayEmptySound plays the pistol's dry fire on the weapon channel once ResetEmptySound has
    /// set m_iPlayEmptySound, and not before.
    #[test]
    fn the_pistol_dry_fire_plays_once_the_empty_flag_is_reset() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        spawned_player(&mut game, &mut eng);
        let item = weapons::inventory::give_named_item(
            &mut game.state,
            &mut eng,
            &game.ids,
            &game.rules,
            &mut game.players,
            1,
            "weapon_usp",
            &Default::default(),
        )
        .expect("an edict is free");
        // The give and the spawn emit their own sounds, which are not the dry fire.
        eng.sounds.clear();
        weapons::base::play_empty_sound(&game.state, &mut eng, &Default::default(), 1, item);
        assert!(eng.sounds.is_empty(), "the flag is clear, so nothing plays");
        weapons::base::reset_empty_sound(&mut game.state, &mut eng, &Default::default(), item);
        weapons::base::play_empty_sound(&game.state, &mut eng, &Default::default(), 1, item);
        assert_eq!(
            eng.sounds.last(),
            Some(&(
                1,
                consts::CHAN_WEAPON,
                "weapons/dryfire_pistol.wav".to_string(),
                0.8,
                consts::ATTN_NORM,
                0,
                consts::PITCH_NORM,
            ))
        );
    }

    /// GetWeaponData writes the row of each held weapon that UseDecrement keeps predicted, keyed by
    /// its id, and leaves the other rows zero.
    #[test]
    fn get_weapon_data_writes_the_held_weapons_rows() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        spawned_player(&mut game, &mut eng);
        let give = |game: &mut Game, eng: &mut Double, name: &str| {
            weapons::inventory::give_named_item(
                &mut game.state,
                eng,
                &game.ids,
                &game.rules,
                &mut game.players,
                1,
                name,
                &Default::default(),
            )
            .expect("an edict is free")
        };
        let usp = give(&mut game, &mut eng, "weapon_usp");
        let _knife = give(&mut game, &mut eng, "weapon_knife");
        {
            let weapon = game.state.weapons.get_mut(usp).expect("USP row");
            weapon.start_throw = 1.25;
            weapon.release_throw = 2.5;
        }
        let clip = game.state.weapons.get(usp).expect("row").clip;
        let info = game.get_weapon_data(&mut eng, 1).expect("the data");
        assert_eq!(
            info[weapons::WeaponId::Usp as usize].m_i_id,
            weapons::WeaponId::Usp as i32
        );
        assert_eq!(info[weapons::WeaponId::Usp as usize].m_i_clip, clip);
        assert_eq!(info[weapons::WeaponId::Usp as usize].fuser2, 1.25);
        assert_eq!(info[weapons::WeaponId::Usp as usize].fuser3, 2.5);
        assert_eq!(
            info[weapons::WeaponId::Knife as usize].m_i_id,
            weapons::WeaponId::Knife as i32
        );
        // The spawn's default items include a glock18, so the unheld weapon is the AK-47.
        assert_eq!(info[weapons::WeaponId::Ak47 as usize].m_i_id, 0);
    }

    /// Switching away from a reloading USP cancels m_fInReload and m_fInSpecialReload in its next
    /// client weapon data (CBasePlayerWeapon::Holster).
    #[test]
    fn holstering_a_weapon_cancels_reload_and_special_reload() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let items = holding(&mut game, &mut eng, &["weapon_usp", "weapon_ak47"]);
        let (usp, ak47) = (items[0], items[1]);
        {
            let player = game.players.get_mut(&1).expect("player");
            assert!(weapons::inventory::switch_weapon(
                &mut game.state,
                &mut eng,
                &game.rules,
                1,
                player,
                usp,
                &Default::default()
            ));
        }
        {
            let weapon = game.state.weapons.get_mut(usp).expect("USP row");
            weapon.in_reload = true;
            weapon.in_special_reload = 2;
        }
        {
            let player = game.players.get_mut(&1).expect("player");
            assert!(weapons::inventory::switch_weapon(
                &mut game.state,
                &mut eng,
                &game.rules,
                1,
                player,
                ak47,
                &Default::default()
            ));
        }

        let data = game.get_weapon_data(&mut eng, 1).expect("weapon data");
        let usp_data = &data[weapons::WeaponId::Usp as usize];
        assert_eq!(usp_data.m_f_in_reload, 0);
        assert_eq!(usp_data.m_f_in_special_reload, 0);
    }

    /// GiveNamedItem ignores a failed DispatchSpawn and still dispatches its touch. CItem::Spawn
    /// has marked this no-floor battery FL_KILLME, so DispatchTouch skips the touch and the slot
    /// remains allocated until the engine's free pass.
    #[test]
    fn give_named_item_defers_a_no_floor_item_and_skips_its_touch() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        spawned_player(&mut game, &mut eng);
        eng.ent_mut(1).expect("player").origin = [0.0, 3000.0, 64.0];
        let armor = eng.ent(1).expect("player").armorvalue;
        eng.sent.clear();
        eng.removed.clear();

        let item = weapons::inventory::give_named_item(
            &mut game.state,
            &mut eng,
            &game.ids,
            &game.rules,
            &mut game.players,
            1,
            "item_battery",
            &Default::default(),
        )
        .expect("the marked item is still returned");

        assert!(eng.marked_for_removal(item));
        assert!(eng.removed.is_empty(), "the engine has not freed it yet");
        assert_eq!(eng.ent(1).expect("player").armorvalue, armor);
        assert!(
            eng.sent
                .iter()
                .all(|(_, kind, _)| *kind != game.ids.get(Msg::ItemPickup)),
            "FL_KILLME skips ItemTouch"
        );
        assert_eq!(
            eng.create_entity(),
            Some(item + 1),
            "the marked item still holds its ED_Alloc slot"
        );
    }

    /// CREATE_NAMED_ENTITY frees an unknown classname at once, so GiveNamedItem returns null and a
    /// later allocation reuses its edict slot.
    #[test]
    fn give_named_item_frees_an_unknown_classname_and_reuses_its_slot() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        spawned_player(&mut game, &mut eng);
        let slot = eng.create_entity().expect("an edict is free");
        eng.remove_entity(slot);
        eng.removed.clear();
        let alerts = eng.alerts.len();

        assert_eq!(
            weapons::inventory::give_named_item(
                &mut game.state,
                &mut eng,
                &game.ids,
                &game.rules,
                &mut game.players,
                1,
                "weapon_not_real",
                &Default::default()
            ),
            None
        );
        assert_eq!(eng.removed, [slot]);
        let line = |text: &str| (AlertType::Console, text.to_string());
        assert_eq!(
            eng.alerts[alerts..],
            [
                line("Can't create entity: weapon_not_real\n"),
                line("NULL Ent in GiveNamedItem!\n")
            ]
        );
        assert_eq!(eng.create_entity(), Some(slot));
    }

    /// PF_SetClientMaxspeed complains about an edict that is no player slot, and sets the speed all
    /// the same.
    #[test]
    fn the_max_speed_of_a_non_client_is_set_after_a_console_line() {
        let mut eng = Double::new(16);
        let max = eng.max_clients();
        for (ent, prints) in [(1, 0), (max, 0), (0, 1), (max + 1, 1)] {
            eng.prints.clear();
            player::spawn::set_client_maxspeed(&mut eng, ent, 7.0);
            assert_eq!(eng.ent(ent).expect("a slot").maxspeed, 7.0, "{ent}");
            let want = vec!["tried to PF_SetClientMaxspeed a non-client\n"; prints];
            assert_eq!(eng.prints, want, "{ent}");
        }
    }

    /// Holds `buttons` for one post-think, then releases them for the next.
    fn press(game: &mut Game, eng: &mut Double, buttons: i32) {
        eng.ent_mut(1).expect("player").button = buttons;
        game.player_post_think(eng, 1);
        eng.ent_mut(1).expect("player").button = 0;
        game.player_post_think(eng, 1);
    }

    /// Gives the named weapon, switches to it, and returns the player's item of that name. A weapon
    /// the player already holds (a terrorist's default glock18) merges into the held one and the
    /// given copy is removed (AddPlayerItem), so the held item is looked up by name. The round has
    /// left its freeze period (CanShoot).
    fn held_weapon(game: &mut Game, eng: &mut Double, name: &str) -> u16 {
        spawned_player(game, eng);
        game.rules.freeze_period = false;
        weapons::inventory::give_named_item(
            &mut game.state,
            eng,
            &game.ids,
            &game.rules,
            &mut game.players,
            1,
            name,
            &Default::default(),
        )
        .expect("an edict is free");
        let player = game.players.get_mut(&1).expect("player");
        let item = weapons::select::get_item_by_name(&game.state, eng, player, name)
            .expect("the player holds the weapon");
        weapons::inventory::switch_weapon(
            &mut game.state,
            eng,
            &game.rules,
            1,
            player,
            item,
            &Default::default(),
        );
        player.can_shoot = true;
        eng.sent.clear();
        item
    }

    /// Runs post-thinks at 0.1 s frames until `seconds` have counted down: the predicted next
    /// attacks and idles are countdowns (can_attack).
    fn run_timers(game: &mut Game, eng: &mut Double, seconds: f32) {
        eng.frametime = 0.1;
        for _ in 0..(seconds / 0.1).ceil() as usize + 1 {
            game.player_post_think(eng, 1);
        }
    }

    /// Whether any message the server sent carries `needle` as bytes.
    fn sent_contains(eng: &Double, needle: &[u8]) -> bool {
        eng.sent
            .iter()
            .any(|(_, _, b)| b.windows(needle.len()).any(|w| w == needle))
    }

    /// A standing USP shot (USPFire) sets next primary attack to 0.15 (the 0.225 cycle less the
    /// 0.075 of USPFire), the idle to 2.0, punches the view by 2.0, and plays the event with the
    /// unsilenced flags.
    #[test]
    fn usp_shot_sets_the_timers_punch_and_event() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        eng.set_time(10.0);
        let item = held_weapon(&mut game, &mut eng, "weapon_usp");
        clear_next_attack(&mut game);
        let clip = game.state.weapons.get(item).expect("row").clip;
        let punch_before = eng.ent(1).expect("player").punchangle[0];

        press(&mut game, &mut eng, 1 << 0);

        let row = game.state.weapons.get(item).expect("row");
        assert_eq!(row.clip, clip - 1);
        assert!((row.next_primary_attack - 0.15).abs() < 1e-6);
        assert_eq!(row.time_weapon_idle, 2.0);
        assert_eq!(
            eng.ent(1).expect("player").punchangle[0],
            punch_before - 2.0
        );
        assert_ne!(
            eng.ent(1).expect("player").effects & (1 << 1),
            0,
            "EF_MUZZLEFLASH"
        );
        let shot = eng.events.last().expect("the USP event");
        assert_eq!(shot.0, 1, "FEV_NOTHOST");
        assert_eq!(
            shot.2,
            game.state.weapon_precache[weapons::WeaponId::Usp as usize].events[0]
        );
        assert_eq!(shot.4.bparam1, 0, "the clip is not empty");
        assert_eq!(shot.4.bparam2, 0, "not silenced");
    }

    /// SecondaryAttack toggles WPNSTATE_USP_SILENCED and sets the timers to USP_ADJUST_SIL_TIME,
    /// 3.13. The next shot is silenced: the event has bparam2 set and no muzzle flash is added.
    #[test]
    fn usp_silencer_toggle_makes_the_next_shot_silenced_without_muzzle_flash() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        eng.set_time(10.0);
        let item = held_weapon(&mut game, &mut eng, "weapon_usp");
        clear_next_attack(&mut game);

        // IN_ATTACK2.
        press(&mut game, &mut eng, 1 << 11);
        let row = game.state.weapons.get(item).expect("row");
        assert_ne!(row.weapon_state & weapons::base::WPNSTATE_USP_SILENCED, 0);
        assert_eq!(row.next_secondary_attack, 3.13);
        assert_eq!(row.time_weapon_idle, 3.13);

        eng.ent_mut(1).expect("player").effects = 0;
        run_timers(&mut game, &mut eng, 3.2);
        press(&mut game, &mut eng, 1 << 0);
        let shot = eng.events.last().expect("the USP event");
        assert_eq!(shot.4.bparam2, 1, "silenced");
        assert_eq!(
            eng.ent(1).expect("player").effects & (1 << 1),
            0,
            "no muzzle flash"
        );
    }

    /// The glock's SecondaryAttack toggles burst fire and prints the mode in the center of the
    /// screen (`#Switch_To_BurstFire`, `#Switch_To_SemiAuto`).
    #[test]
    fn glock_secondary_attack_toggles_burst_with_a_center_message() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        eng.set_time(10.0);
        let item = held_weapon(&mut game, &mut eng, "weapon_glock18");
        clear_next_attack(&mut game);

        press(&mut game, &mut eng, 1 << 11);
        // WPNSTATE_GLOCK18_BURST_MODE.
        assert_ne!(
            game.state.weapons.get(item).expect("row").weapon_state & (1 << 1),
            0
        );
        assert!(sent_contains(&eng, b"#Switch_To_BurstFire"));

        eng.sent.clear();
        // The toggle's 0.3 s cooldown counts down in pt_end.
        run_timers(&mut game, &mut eng, 0.3);
        eng.sent.clear();
        press(&mut game, &mut eng, 1 << 11);
        assert_eq!(
            game.state.weapons.get(item).expect("row").weapon_state & (1 << 1),
            0
        );
        assert!(sent_contains(&eng, b"#Switch_To_SemiAuto"));
    }

    /// A burst (FireRemaining) fires three rounds: the first from GLOCK18Fire and two from
    /// FireRemaining 0.1 s apart. The clip pays three and the reserve none.
    #[test]
    fn glock_burst_fires_three_rounds_for_three_clip_and_no_reserve() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        eng.set_time(10.0);
        let item = held_weapon(&mut game, &mut eng, "weapon_glock18");
        clear_next_attack(&mut game);
        {
            let row = game.state.weapons.get_mut(item).expect("row");
            row.weapon_state |= 1 << 1;
            row.clip = 20;
        }
        let reserve = game.players[&1].ammo_9mm;
        eng.events.clear();

        press(&mut game, &mut eng, 1 << 0);
        eng.set_time(10.15);
        game.player_post_think(&mut eng, 1);
        eng.set_time(10.25);
        game.player_post_think(&mut eng, 1);

        assert_eq!(eng.events.len(), 3);
        assert_eq!(game.state.weapons.get(item).expect("row").clip, 17);
        assert_eq!(game.players[&1].ammo_9mm, reserve);
    }

    /// FireRemaining stops at an empty clip: with two rounds left the burst fires two, and the
    /// third step clamps the clip to 0 and cancels the rest.
    #[test]
    fn glock_burst_stops_when_the_clip_runs_out() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        eng.set_time(10.0);
        let item = held_weapon(&mut game, &mut eng, "weapon_glock18");
        clear_next_attack(&mut game);
        {
            let row = game.state.weapons.get_mut(item).expect("row");
            row.weapon_state |= 1 << 1;
            row.clip = 2;
        }
        game.players.get_mut(&1).expect("player").ammo_9mm = 10;
        eng.events.clear();

        press(&mut game, &mut eng, 1 << 0);
        eng.set_time(10.15);
        game.player_post_think(&mut eng, 1);
        eng.set_time(10.25);
        game.player_post_think(&mut eng, 1);
        eng.set_time(10.35);
        game.player_post_think(&mut eng, 1);

        assert_eq!(eng.events.len(), 2);
        let row = game.state.weapons.get(item).expect("row");
        assert_eq!(row.clip, 0);
        assert_eq!(row.glock18_shoot, 0.0, "the burst is cancelled");
    }

    /// The glock's Reload does nothing when the reserve is empty, so the clip stays where it is.
    #[test]
    fn glock_reload_with_no_reserve_does_nothing() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        eng.set_time(10.0);
        let item = held_weapon(&mut game, &mut eng, "weapon_glock18");
        clear_next_attack(&mut game);
        let row = game.state.weapons.get_mut(item).expect("row");
        row.clip = 5;
        row.next_primary_attack = -0.1;
        game.players.get_mut(&1).expect("player").ammo.fill(0);

        // IN_RELOAD.
        press(&mut game, &mut eng, 1 << 13);
        let row = game.state.weapons.get(item).expect("row");
        assert_eq!((row.clip, row.in_reload), (5, false));
    }

    /// Cmd_Argv(1) of `follow`: a quoted name is one argument with the quotes off (COM_Parse), a
    /// bare word is itself, and nothing past the last argument.
    #[test]
    fn follow_takes_a_quoted_name_as_one_argument() {
        assert_eq!(cmd_argv("follow \"Two Words\"", 1), "Two Words");
        assert_eq!(cmd_argv("follow Bob", 1), "Bob");
        assert_eq!(cmd_argv("follow", 1), "");
    }

    /// CHalfLifeTraining bypasses the normal spectator/team-menu path: ClientPutInServer calls
    /// Spawn, whose PlayerSpawn override makes the client a CT at info_player_start and hides the
    /// training HUD parts.
    #[test]
    fn a_training_client_starts_as_a_hidden_hud_ct_at_info_player_start() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        eng.cvar_set_float(CvarRef::Name("deathmatch"), 0.0);
        entity(&mut game, &mut eng, 0, &[("classname", "worldspawn")]);
        entity(
            &mut game,
            &mut eng,
            2,
            &[
                ("classname", "info_player_start"),
                ("origin", "10 20 30"),
                ("angles", "0 90 0"),
            ],
        );
        game.server_activate(&mut eng, 1);
        game.client_put_in_server(&mut eng, 1);

        let player = &game.players[&1];
        assert_eq!(player.team, Some(player::Team::CounterTerrorist));
        assert_eq!(player.joining, player::Joining::Joined);
        assert_eq!(eng.ent(1).map(|v| v.origin), Some([10.0, 20.0, 31.0]));
        assert_eq!(eng.ent(1).map(|v| v.angles), Some([0.0, 90.0, 0.0]));
        assert_eq!(
            player.hud.hide_hud
                & (player::HIDEHUD_WEAPONS
                    | player::HIDEHUD_HEALTH
                    | player::HIDEHUD_TIMER
                    | player::HIDEHUD_MONEY),
            player::HIDEHUD_WEAPONS
                | player::HIDEHUD_HEALTH
                | player::HIDEHUD_TIMER
                | player::HIDEHUD_MONEY
        );
    }

    /// HandleSignals always commits map-touch signals. Only its inferred buy/bomb/rescue zone work
    /// is multiplayer-only, so a training buyzone can feed PlayerThink's GetState check.
    #[test]
    fn a_training_buy_signal_is_committed_without_multiplayer_zone_inference() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        eng.cvar_set_float(CvarRef::Name("deathmatch"), 0.0);
        entity(&mut game, &mut eng, 0, &[("classname", "worldspawn")]);
        entity(
            &mut game,
            &mut eng,
            2,
            &[("classname", "info_player_start")],
        );
        game.server_activate(&mut eng, 1);
        game.client_put_in_server(&mut eng, 1);

        game.players
            .get_mut(&1)
            .expect("the training player")
            .signals
            .signal(buy::SIGNAL_BUY);
        let (state, mut actors) = game.split();
        player::signals::handle_signals(&mut eng, &mut actors, &state.spawn_points, 0, 1);

        assert_ne!(
            game.players[&1].signals.get_state() & buy::SIGNAL_BUY,
            0,
            "the direct func_buyzone signal survives HandleSignals in training"
        );
    }

    /// CBasePlayerAmmo::Spawn only schedules a no-respawn ammo item for removal in multiplayer.
    /// Training leaves the placed ammo until its DefaultTouch consumes it.
    #[test]
    fn training_does_not_remove_a_norespawn_ammo_item_at_spawn() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        eng.cvar_set_float(CvarRef::Name("deathmatch"), 0.0);
        entity(&mut game, &mut eng, 0, &[("classname", "worldspawn")]);
        entity(
            &mut game,
            &mut eng,
            3,
            &[
                ("classname", "ammo_9mm"),
                // SF_NORESPAWN is BIT(30), not the unrelated low-bit map flag.
                ("spawnflags", "1073741824"),
            ],
        );

        let ammo = game.state.ammo.get(&3).expect("the placed ammo");
        assert_eq!(ammo.think, None);
        assert!(ammo.touch);
    }

    /// CHalfLifeTraining::PlayerKilled has no CHalfLifeMultiplay score or DeathMsg work: a client
    /// kill changes the player into a corpse but leaves its score counters and DeathMsg stream
    /// alone.
    #[test]
    fn a_training_player_death_has_no_score_or_death_message() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        eng.set_time(10.0);
        game.game_init(&mut eng);
        eng.cvar_set_float(CvarRef::Name("deathmatch"), 0.0);
        entity(&mut game, &mut eng, 0, &[("classname", "worldspawn")]);
        entity(
            &mut game,
            &mut eng,
            2,
            &[("classname", "info_player_start")],
        );
        game.server_activate(&mut eng, 1);
        game.client_put_in_server(&mut eng, 1);
        eng.sent.clear();

        game.client_kill(&mut eng, 1);

        let death_msg = game.ids.get(Msg::DeathMsg);
        assert!(eng.sent.iter().all(|(_, kind, _)| *kind != death_msg));
        assert_eq!(eng.ent(1).map(|v| v.frags), Some(0.0));
        assert_eq!(game.players[&1].deaths, 0);
    }

    /// CHalfLifeTraining inherits ServerActivate but overrides CheckMapConditions with an empty
    /// body, so objective entities do not give it multiplayer map flags.
    #[test]
    fn a_training_server_does_not_infer_multiplayer_map_conditions() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        eng.cvar_set_float(CvarRef::Name("deathmatch"), 0.0);
        entity(&mut game, &mut eng, 0, &[("classname", "worldspawn")]);
        entity(&mut game, &mut eng, 2, &[("classname", "func_bomb_target")]);

        game.server_activate(&mut eng, 1);

        assert!(!game.rules.map_has_bomb_zone());
    }

    /// With no C4 ammo, training clears only the C4 bit and active item, then drops that item for
    /// removal. It does not use RemoveBomb's icon, score, or progress-bar side effects.
    #[test]
    fn training_c4_ammo_depletion_removes_only_the_active_c4_item() {
        let mut game = Game::default();
        // WeaponsPrecache temporarily makes every class.  It needs enough edicts to reach C4,
        // as a real server has; a small Double intentionally exhausts before that registry row.
        let mut eng = Double::new(64);
        game.game_init(&mut eng);
        eng.cvar_set_float(CvarRef::Name("deathmatch"), 0.0);
        entity(&mut game, &mut eng, 0, &[("classname", "worldspawn")]);
        entity(
            &mut game,
            &mut eng,
            2,
            &[("classname", "info_player_start")],
        );
        game.server_activate(&mut eng, 1);
        game.client_put_in_server(&mut eng, 1);
        // ClientPutInServer's recursive Spawn leaves its ordinary HUD snapshot for this first
        // PreThink.  Deliver it before observing just the C4 branch below.
        game.player_pre_think(&mut eng, 1);
        entity(&mut game, &mut eng, 3, &[("classname", "weapon_c4")]);
        let c4 = 3;
        let player = game.players.get_mut(&1).expect("training player");
        assert!(weapons::inventory::add_player_item(
            &mut game.state,
            &mut eng,
            &game.ids,
            &game.rules,
            1,
            player,
            c4,
            &Default::default()
        ));
        weapons::base::attach_to_player(&mut game.state, &mut eng, &Default::default(), c4, 1);
        player.active = Some(c4);
        player.has_c4 = true;
        let c4_ammo =
            usize::try_from(game.state.registry.ammo_index(Some("C4"))).expect("the C4 ammo slot");
        game.players.get_mut(&1).expect("training player").ammo[c4_ammo] = 0;
        eng.sent.clear();

        game.player_pre_think(&mut eng, 1);

        let player = &game.players[&1];
        assert!(!player.has_c4);
        assert_eq!(player.active, None);
        assert!(
            weapons::select::get_item_by_name(&game.state, &eng, player, "weapon_c4").is_none()
        );
        assert_eq!(
            eng.ent(1).expect("training player").weapons & (1 << WeaponId::C4 as u8),
            0
        );
        let weapon = game.state.weapons.get(c4).expect("the dropped C4 row");
        assert_eq!(weapon.think, weapons::base::Think::Remove);
        assert!(!weapon.touch);
        assert_eq!(eng.ent(c4).expect("the dropped C4 edict").nextthink, 0.1);
        let forbidden = [Msg::StatusIcon, Msg::ScoreAttrib, Msg::BarTime];
        assert!(
            eng.sent.iter().all(|(_, kind, _)| {
                !forbidden
                    .iter()
                    .any(|message| game.ids.get(*message) == *kind)
            }),
            "the exact C4 cleanup has no extra HUD side effects: {:?}",
            eng.sent
        );
    }

    /// Training fills a player who stays in a buy zone to $16000 and marks the Money update as a
    /// changed account.
    #[test]
    fn training_buy_zone_refill_marks_the_money_update_changed() {
        let mut game = Game::default();
        let mut eng = Double::new(8);
        game.game_init(&mut eng);
        eng.cvar_set_float(CvarRef::Name("deathmatch"), 0.0);
        entity(&mut game, &mut eng, 0, &[("classname", "worldspawn")]);
        entity(
            &mut game,
            &mut eng,
            2,
            &[("classname", "info_player_start")],
        );
        game.server_activate(&mut eng, 1);
        game.client_put_in_server(&mut eng, 1);
        game.players
            .get_mut(&1)
            .expect("training player")
            .signals
            .signal(buy::SIGNAL_BUY);
        // The half-second UpdateClientData work commits the touch before the next PlayerThink.
        let (state, mut actors) = game.split();
        player::signals::handle_signals(&mut eng, &mut actors, &state.spawn_points, 0, 1);
        assert!(!game.rules.is_multiplayer());
        assert_ne!(game.players[&1].signals.get_state() & buy::SIGNAL_BUY, 0);
        assert_eq!(eng.cvar_get_float(CvarRef::Name("mp_maxmoney")), 16_000.0);
        eng.set_time(2.0);
        game.rules.training_player_think(
            &mut game.state,
            &mut eng,
            &game.ids,
            &mut game.players,
            1,
            &Default::default(),
        );
        eng.set_time(8.0);
        eng.sent.clear();

        game.rules.training_player_think(
            &mut game.state,
            &mut eng,
            &game.ids,
            &mut game.players,
            1,
            &Default::default(),
        );

        assert_eq!(game.players[&1].account, 16_000);
        let money = game.ids.get(Msg::Money);
        let bodies: Vec<_> = eng
            .sent
            .iter()
            .filter(|(_, kind, _)| *kind == money)
            .map(|(_, _, body)| body.clone())
            .collect();
        assert_eq!(bodies, vec![vec![0x80, 0x3e, 0, 0, 1]]);
    }
}
