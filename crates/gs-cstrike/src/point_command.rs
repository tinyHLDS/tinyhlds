//! point_clientcommand and point_servercommand.

use gs_proto::text::Text as _;
use std::borrow::Cow;
use std::collections::BTreeMap;

use gs_hooks::surface::{AlertType, CvarRef, EngineApi};

use crate::consts::{FL_SPECTATOR, SOLID_NOT};
use crate::entity::GameState;
use crate::entvars::is_entvars_key;
use crate::factory::Keys;
use crate::kind::Kind;
use crate::player::{Player, FL_FAKECLIENT};
use crate::FL_DORMANT;

/// MAX_POINT_CMDS.
const MAX_COMMANDS: usize = 16;
/// SF_POINT_CMD_NORESET.
const SF_NORESET: i32 = 1;

/// One `command_t<64>` of CPointBaseCommand.
#[derive(Debug, PartialEq)]
pub(crate) struct Command {
    name: String,
    value: String,
    value_initial: String,
}

/// The fields CPointBaseCommand shares between the server and client entities.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct PointCommand {
    commands: Vec<Command>,
}

/// The `char command[128]` used by the two original `Execute` functions. The last byte is the
/// C-string terminator, leaving 127 bytes for command text.
struct CommandText {
    bytes: [u8; 127],
    len: usize,
}

impl CommandText {
    fn push(&mut self, text: &str) {
        let text = text.raw();
        let count = (self.bytes.len() - self.len).min(text.len());
        self.bytes[self.len..self.len + count].copy_from_slice(&text[..count]);
        self.len += count;
    }

    fn text(&self) -> Cow<'_, str> {
        gs_proto::text::decode(&self.bytes[..self.len])
    }
}

/// `Q_strlcpy` into a `char[64]`: the C string before a NUL, at most 63 bytes.
fn command_text_slice(text: &str) -> Cow<'_, str> {
    gs_proto::text::cut(text.split('\0').next().unwrap_or_default(), 63)
}

fn command_text(text: &str) -> String {
    command_text_slice(text).into_owned()
}

/// One `Q_vsnprintf(command, 128, ...)` result. A too-long command loses its ending quote and
/// line end, so PF_stuffcmd_I/PF_localcmd_I rejects it through ValidCmd.
fn execute_text(name: &str, value: &str, quote_empty: bool) -> CommandText {
    let mut text = CommandText {
        bytes: [0; 127],
        len: 0,
    };
    text.push(name);
    if quote_empty || !value.is_empty() {
        text.push(" \"");
        text.push(value);
        text.push("\"\n");
    } else {
        text.push("\n");
    }
    text
}

/// Replaces a remembered `char[64]` value without allocating during an entity Use.
fn set_command_text(target: &mut String, text: &str) {
    target.clear();
    target.push_str(&command_text_slice(text));
}

/// ED_ParseEdict has already consumed `classname`; the later parse also skips a pair whose
/// value exactly equals the classname. DispatchKeyValue then consumes all entvars fields before
/// the class sees one. The remaining map keys arrive here in their original order.
fn commands(keys: &Keys, classname: &str) -> Vec<Command> {
    keys.iter()
        .filter(|(_, value)| value != classname)
        .filter(|(key, _)| !is_entvars_key(key))
        .take(MAX_COMMANDS)
        .map(|(name, value)| {
            let value = command_text(value);
            Command {
                name: command_text(name),
                value: if value.is_empty() || value == "-" {
                    String::new()
                } else {
                    value
                },
                value_initial: String::with_capacity(63),
            }
        })
        .collect()
}

fn spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
    kind: Kind,
) -> bool {
    let classname = eng.ent(ent).map_or("", |v| v.classname.as_str());
    state.point_commands.insert(
        ent,
        PointCommand {
            commands: commands(keys, classname),
        },
    );
    state.set_kind(ent, kind);
    if let Some(v) = eng.ent_mut(ent) {
        // CPointEntity::Spawn.
        v.solid = SOLID_NOT;
    }
    true
}

pub(crate) fn point_clientcommand_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    spawn(state, eng, ent, keys, Kind::PointClientCommand)
}

/// Sends each command through CLIENT_COMMAND, which is PF_stuffcmd_I in the engine.
pub(crate) fn client_use(
    hooks: &gs_hooks::CombatHooks,
    state: &GameState,
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    let client = if eng.max_clients() == 1 {
        Some(1)
    } else {
        activator.filter(|&activator| {
            let client = players.contains_key(&activator)
                && eng
                    .ent(activator)
                    .is_some_and(|v| v.flags & FL_SPECTATOR == 0);
            if !crate::questions::is_player(hooks, eng, activator, client) {
                return false;
            }
            let own = players
                .get(&activator)
                .is_some_and(|player| player.bot.is_none())
                && eng
                    .ent(activator)
                    .is_some_and(|v| v.flags & FL_FAKECLIENT == 0);
            crate::questions::is_net_player(hooks, eng, activator, own)
                && eng
                    .ent(activator)
                    .is_some_and(|v| v.flags & FL_DORMANT == 0)
        })
    };
    let Some(client) = client else {
        return;
    };
    let Some(point) = state.point_commands.get(&ent) else {
        return;
    };
    for command in &point.commands {
        let text = execute_text(&command.name, &command.value, true);
        eng.stuff_cmd(client, &text.text());
    }
}

pub(crate) fn server_use(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if eng.cvar_get_float(CvarRef::Name("mp_allow_point_servercommand")) == 0.0 {
        eng.alert_message(
            AlertType::Warning,
            b"point_servercommand usage blocked by mp_allow_point_servercommand setting\n",
        );
        return;
    }
    let Some(point) = state.point_commands.get_mut(&ent) else {
        return;
    };
    for command in &mut point.commands {
        let current = eng.cvar_get_string(CvarRef::Name(&command.name));
        if !current.is_empty() && !command.value.eq_ignore_ascii_case(current) {
            set_command_text(&mut command.value_initial, current);
        }
        let text = execute_text(&command.name, &command.value, false);
        eng.server_command(&text.text());
    }
}

pub(crate) fn point_servercommand_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    spawn(state, eng, ent, keys, Kind::PointServerCommand)
}

/// Queues the remembered values and clears them after a level teardown or entity removal.
fn reset_commands(point: &mut PointCommand, eng: &mut dyn EngineApi, no_reset: bool) -> bool {
    let mut reset = false;
    if !no_reset {
        for command in &point.commands {
            if !command.value_initial.is_empty() {
                let text = execute_text(&command.name, &command.value_initial, true);
                eng.server_command(&text.text());
                reset = true;
            }
        }
    }
    for command in &mut point.commands {
        command.value_initial.clear();
    }
    reset
}

/// The command buffer runs while the entity still owns its row. In a level teardown the engine runs
/// the requested SERVER_EXECUTE before the next map loader; an in-frame removal still waits for its
/// next console pass.
pub(crate) fn on_destroy(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let no_reset = eng.ent(ent).is_some_and(|v| v.spawnflags & SF_NORESET != 0);
    let Some(point) = state.point_commands.get_mut(&ent) else {
        return;
    };
    if reset_commands(point, eng, no_reset) {
        eng.server_execute();
    }
    state.point_commands.remove(&ent);
}

/// Keeps the row while a failed map load returns to the old game, but consumes the remembered
/// values just as CPointBaseCommand::OnDestroy does when the old map is actually freed.
pub(crate) fn on_deactivate(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let no_reset = eng.ent(ent).is_some_and(|v| v.spawnflags & SF_NORESET != 0);
    let Some(point) = state.point_commands.get_mut(&ent) else {
        return;
    };
    if reset_commands(point, eng, no_reset) {
        eng.server_execute();
    }
}

#[cfg(test)]
mod tests {
    use gs_hooks::surface::{AlertType, CvarRef, EngineApi, GameDll};

    use crate::double::Double;
    use crate::fire::{remove_entity, use_entity, util_remove};
    use crate::kind::UseType;
    use crate::multiplay::cleanup::clean_up_map;
    use crate::player::{Player, FL_CLIENT, FL_FAKECLIENT};
    use crate::{Game, FL_DORMANT};

    const SERVER: u16 = 9;
    const CLIENT: u16 = 10;

    fn spawn(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(String, String)]) -> bool {
        for (key, value) in keys {
            game.key_value(eng, ent, key, value);
        }
        game.spawn(eng, ent)
    }

    fn use_point(game: &mut Game, eng: &mut Double, ent: u16, activator: Option<u16>) {
        let (state, mut actors) = game.split();
        use_entity(
            state,
            &mut actors,
            eng,
            ent,
            activator,
            None,
            UseType::Toggle,
        );
    }

    #[test]
    fn server_commands_keep_the_map_order_and_first_sixteen_post_parser_keys() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.cvar_register("mp_allow_point_servercommand", "0", 0);
        let long_name = "n".repeat(64);
        let long_value = "v".repeat(64);
        let utf8_value = "é".repeat(31);
        let mut keys = vec![
            ("classname".into(), "point_servercommand".into()),
            ("targetname".into(), "not_a_command".into()),
            ("one".into(), "first".into()),
            ("bare".into(), "-".into()),
            ("empty".into(), "".into()),
            ("same_as_class".into(), "point_servercommand".into()),
            ("utf8".into(), utf8_value.clone()),
            (long_name.clone(), long_value.clone()),
        ];
        for number in 0..11 {
            keys.push((format!("key{number}"), format!("value{number}")));
        }
        keys.push(("seventeenth".into(), "must_not_run".into()));
        assert!(spawn(&mut game, &mut eng, SERVER, &keys));

        use_point(&mut game, &mut eng, SERVER, None);
        assert_eq!(
            eng.alerts,
            [(
                AlertType::Warning,
                "point_servercommand usage blocked by mp_allow_point_servercommand setting\n"
                    .into(),
            )]
        );
        assert!(eng.server_cmds.is_empty());

        eng.cvar_set_string(CvarRef::Name("mp_allow_point_servercommand"), "1");
        use_point(&mut game, &mut eng, SERVER, None);
        let mut want = vec![
            "one \"first\"\n".to_string(),
            "bare\n".to_string(),
            "empty\n".to_string(),
            format!("utf8 \"{utf8_value}\"\n"),
        ];
        want.extend((0..11).map(|number| format!("key{number} \"value{number}\"\n")));
        assert_eq!(eng.server_cmds, want);
        assert_eq!(
            eng.prints,
            [format!(
                "Error, bad server command {} \"{}\n",
                "n".repeat(63),
                "v".repeat(62)
            )]
        );
    }

    #[test]
    fn server_command_restores_the_latest_value_only_when_the_engine_frees_it() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.cvar_register("mp_allow_point_servercommand", "1", 0);
        eng.cvar_register("skill", "first", 0);
        assert!(spawn(
            &mut game,
            &mut eng,
            SERVER,
            &[
                ("classname".into(), "point_servercommand".into()),
                ("skill".into(), "map_value".into()),
            ],
        ));

        use_point(&mut game, &mut eng, SERVER, None);
        eng.cvar_set_string(CvarRef::Name("skill"), "second");
        use_point(&mut game, &mut eng, SERVER, None);
        {
            let (state, _) = game.split();
            util_remove(state, &mut eng, SERVER);
        }
        assert!(
            eng.executed.is_empty(),
            "UTIL_Remove waits for the free pass"
        );
        game.release_entity_private_data(&mut eng, SERVER);
        assert_eq!(
            eng.executed,
            [
                "skill \"map_value\"\n",
                "skill \"map_value\"\n",
                "skill \"second\"\n",
            ]
        );

        assert!(spawn(
            &mut game,
            &mut eng,
            CLIENT,
            &[
                ("classname".into(), "point_servercommand".into()),
                ("skill".into(), "third_value".into()),
                ("spawnflags".into(), "1".into()),
            ],
        ));
        use_point(&mut game, &mut eng, CLIENT, None);
        {
            let (state, _) = game.split();
            remove_entity(state, &mut eng, CLIENT);
        }
        assert_eq!(
            eng.executed,
            [
                "skill \"map_value\"\n",
                "skill \"map_value\"\n",
                "skill \"second\"\n",
            ],
            "SF_POINT_CMD_NORESET suppresses the restore on an immediate remove",
        );
    }

    #[test]
    fn client_command_uses_the_human_activator_or_slot_one_in_single_player() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        game.players.insert(1, Player::default());
        eng.ent_mut(1).expect("player edict").flags = FL_CLIENT;
        let long_name = "n".repeat(64);
        let long_value = "v".repeat(64);
        assert!(spawn(
            &mut game,
            &mut eng,
            CLIENT,
            &[
                ("classname".into(), "point_clientcommand".into()),
                ("one".into(), "value".into()),
                (long_name, long_value),
            ],
        ));

        use_point(&mut game, &mut eng, CLIENT, Some(1));
        assert_eq!(eng.stuffs, [(1, "one \"value\"\n".into())]);
        assert_eq!(
            eng.prints,
            [format!(
                "Tried to stuff bad command {} \"{}\n",
                "n".repeat(63),
                "v".repeat(62)
            )]
        );

        eng.ent_mut(1).expect("player edict").flags |= FL_DORMANT;
        use_point(&mut game, &mut eng, CLIENT, Some(1));
        assert_eq!(
            eng.stuffs.len(),
            1,
            "a dormant activator is not a client target"
        );

        eng.ent_mut(1).expect("player edict").flags = FL_CLIENT | FL_FAKECLIENT;
        use_point(&mut game, &mut eng, CLIENT, Some(1));
        assert_eq!(eng.stuffs.len(), 1, "a bot is not a net client target");

        eng.ent_mut(1).expect("player edict").flags = FL_CLIENT;
        game.players.clear();
        eng.set_max_clients(1);
        use_point(&mut game, &mut eng, CLIENT, None);
        assert_eq!(
            eng.stuffs,
            [(1, "one \"value\"\n".into()), (1, "one \"value\"\n".into())]
        );
    }

    #[test]
    fn a_round_restart_and_a_failed_level_load_keep_the_command_list() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.cvar_register("mp_allow_point_servercommand", "1", 0);
        eng.cvar_register("skill", "before", 0);
        assert!(spawn(
            &mut game,
            &mut eng,
            SERVER,
            &[
                ("classname".into(), "point_servercommand".into()),
                ("skill".into(), "map_value".into()),
            ],
        ));
        {
            let (state, mut actors) = game.split();
            clean_up_map(state, &mut actors, &mut eng, 0);
        }
        use_point(&mut game, &mut eng, SERVER, None);
        assert_eq!(eng.server_cmds, ["skill \"map_value\"\n"]);
        game.server_deactivate(&mut eng);
        assert_eq!(
            eng.executed,
            ["skill \"map_value\"\n", "skill \"before\"\n"]
        );
        use_point(&mut game, &mut eng, SERVER, None);
        assert_eq!(
            eng.server_cmds,
            ["skill \"map_value\"\n"],
            "a failed level load keeps the old map's point command usable"
        );
    }

    /// Q_strlcpy and Q_vsnprintf count bytes.
    #[test]
    fn a_cut_through_a_character_keeps_its_first_bytes() {
        use super::{command_text, execute_text};
        use gs_proto::text::Text as _;
        let value = command_text(&("a".repeat(62) + "\u{e9}"));
        assert_eq!(value.raw()[60..], *b"aa\xc3");
        let line = execute_text(&"n".repeat(63), &("v".repeat(61) + "\u{e9}"), false);
        assert_eq!(line.text().raw()[124..], *b"vv\xc3");
    }
}
