//! `say` and `say_team`: Host_Say and SendSayMessage, which sends the SayText user message to each
//! receiver and then to the sender.

use crate::questions;
use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};
use gs_hooks::unicode;
use gs_proto::text::Text as _;

use crate::actors::Actors;
use crate::combat::damage::is_teammate;
use crate::entity::GameState;
use crate::multiplay::is_dormant;
use crate::player::{is_dead, radio, Msg, Player, Team, FL_PROXY};
use crate::rules::is_free_for_all;

/// The wait between two `say` commands, or two `say_team` commands, of a player (InternalCommand).
const COMMAND_GAP: f32 = 0.3;
/// The wait between two chat lines of a player, `m_flLastTalk` (Host_Say).
const TALK_GAP: f32 = 0.66;
/// The bytes of the SayText text and its format: the 128 of `text`, less the newline, the NUL and
/// one more.
const TEXT_ROOM: usize = 128 - 3;
/// The most bytes of the client format and of the place in one message.
const MOST_FORMAT: usize = 100;
const MOST_PLACE: usize = 64;

/// A player's chat timers. All zero when the player has not talked since its spawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Chat {
    /// `m_flLastTalk`.
    last_talk: f32,
    /// `m_flLastCommandTime[CMD_SAY]`.
    last_say: f32,
    /// `m_flLastCommandTime[CMD_SAYTEAM]`.
    last_say_team: f32,
}

impl Chat {
    pub(crate) fn last_talk(&self) -> f32 {
        self.last_talk
    }
    pub(crate) fn last_say(&self) -> f32 {
        self.last_say
    }
    pub(crate) fn last_say_team(&self) -> f32 {
        self.last_say_team
    }
}

/// `m_iIgnoreGlobalChat`: whose chat a player does not read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum IgnoreChat {
    #[default]
    None,
    /// Only teammates are read.
    Enemy,
    /// Nobody is read.
    Team,
}

/// How a line is shown: the format string for the clients, and for the server console what goes
/// before the name.
struct Format<'a> {
    client: &'a str,
    console: &'a str,
    /// The server console shows the place too.
    console_has_place: bool,
}

/// Runs `say`, or `say_team` with `teamonly`, for client `ent`.
pub(crate) fn command(
    state: &GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    teamonly: bool,
    cmd: &str,
) {
    let now = eng.time();
    let Some(sender) = actors.players.get_mut(&ent) else {
        return;
    };
    let last = if teamonly {
        &mut sender.chat.last_say_team
    } else {
        &mut sender.chat.last_say
    };
    if now < *last {
        return;
    }
    *last = now + COMMAND_GAP;
    // m_flLastTalk is set even when the line turns out empty.
    let last_talk = std::mem::replace(&mut sender.chat.last_talk, now);
    if last_talk != 0.0 && f64::from(now) - f64::from(last_talk) < f64::from(TALK_GAP) {
        sender.chat.last_talk = last_talk;
        return;
    }
    host_say(state, actors, eng, ent, teamonly, cmd);
}

/// Host_Say after its wait: the text of the line and its format.
fn host_say(
    state: &GameState,
    actors: &Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    teamonly: bool,
    cmd: &str,
) {
    if crate::cmd_arg(cmd, 1).is_none() {
        return;
    }
    let safe = is_safe(eng);
    let Some(text) = clean(crate::cmd_args(cmd).raw().into_owned(), safe) else {
        return;
    };
    let dead = is_dead(eng, ent);
    let Some(sender) = actors.players.get(&ent) else {
        return;
    };
    let teamonly = teamonly && !(is_free_for_all(eng) && sender.team.is_some());
    let place = if teamonly && sender.team.is_some() {
        radio::place_name(state, eng, ent)
    } else {
        None
    };
    let fallback = eng.cvar_get_float(CvarRef::Name("mp_chat_loc_fallback")) != 0.0;
    let format = format(teamonly, sender, dead, place.is_some(), fallback);
    actors.hooks.send_say_message.dispatch(
        &mut (),
        eng,
        ent,
        cmd,
        teamonly,
        &text,
        format.client,
        format.console,
        dead,
        place,
        format.console_has_place,
        |_, eng, ent, cmd, teamonly, text, client, console, dead, place, console_has_place| {
            let format = Format {
                client,
                console,
                console_has_place,
            };
            send(
                state, actors, eng, ent, teamonly, cmd, text, &format, dead, place,
            )
        },
    );
}

/// The text of Host_Say for the arguments `args`, or None when nothing is left: the first 255
/// bytes without blanks at both ends, one pair of quotes and what cannot be printed. A '%' stays
/// only before an 'l', a space or the end.
///
/// With `safe`, `%` and `#` become their full-width forms, so that no client reads them as a
/// format or as the name of a text, and the blanks that a player cannot see go off both ends.
fn clean(mut text: Vec<u8>, safe: bool) -> Option<Vec<u8>> {
    text.truncate(255);
    unicode::strip_outer_space(&mut text);
    if text.first() == Some(&b'"') {
        text.remove(0);
        text.pop();
    }
    if !unicode::is_valid(&text) {
        text = unicode::repair(&text);
    }
    if safe {
        unicode::strip_unprintable_name(&mut text);
        return Some(widen(&text)).filter(|text| !text.is_empty());
    }
    unicode::strip_unprintable(&mut text);
    for i in 0..text.len() {
        let next = text.get(i + 1);
        if text[i] == b'%' && next.is_some_and(|next| !b"l ".contains(next)) {
            text[i] = b' ';
        }
    }
    Some(text).filter(|text| !text.is_empty())
}

/// `sv_safe_chat`: a chat line reaches the clients as plain text and is cut between characters.
fn is_safe(eng: &mut dyn EngineApi) -> bool {
    eng.cvar_get_float(CvarRef::Name("sv_safe_chat")) != 0.0
}

/// `text` with the full-width forms of `%` and `#`.
fn widen(text: &[u8]) -> Vec<u8> {
    let mut wide = Vec::with_capacity(text.len());
    for byte in text {
        match byte {
            b'#' => wide.extend_from_slice("\u{FF03}".as_bytes()), // lossy: a constant
            b'%' => wide.extend_from_slice("\u{FF05}".as_bytes()), // lossy: a constant
            _ => wide.push(*byte),
        }
    }
    wide
}

/// The first `max` bytes of `text`, less the start of a character that does not fit when `whole`.
fn first(text: &[u8], max: usize, whole: bool) -> &[u8] {
    let mut end = text.len().min(max);
    while whole && end > 0 && text.get(end).is_some_and(|byte| byte & 0xC0 == 0x80) {
        end -= 1;
    }
    &text[..end]
}

/// The format of a line from `sender`. `has_place` is whether the place of the sender is known.
fn format(
    teamonly: bool,
    sender: &Player,
    dead: bool,
    has_place: bool,
    fallback: bool,
) -> Format<'static> {
    let line = |client, console| Format {
        client,
        console,
        console_has_place: false,
    };
    let with_place = |localized, plain, console| Format {
        client: if fallback { plain } else { localized },
        console,
        console_has_place: true,
    };
    match sender.team {
        _ if !teamonly => match dead {
            true if sender.spectator => line("#Cstrike_Chat_AllSpec", "*SPEC* "),
            true => line("#Cstrike_Chat_AllDead", "*DEAD* "),
            false => line("#Cstrike_Chat_All", ""),
        },
        Some(Team::CounterTerrorist) if dead => {
            line("#Cstrike_Chat_CT_Dead", "*DEAD*(Counter-Terrorist) ")
        }
        Some(Team::CounterTerrorist) if has_place => with_place(
            "#Cstrike_Chat_CT_Loc",
            "\x01(Counter-Terrorist) \x03%s1\x01 @ \x04%s3\x01 :  %s2",
            "*(Counter-Terrorist) ",
        ),
        Some(Team::CounterTerrorist) => line("#Cstrike_Chat_CT", "(Counter-Terrorist) "),
        Some(Team::Terrorist) if dead => line("#Cstrike_Chat_T_Dead", "*DEAD*(Terrorist) "),
        Some(Team::Terrorist) if has_place => with_place(
            "#Cstrike_Chat_T_Loc",
            "\x01(Terrorist) \x03%s1\x01 @ \x04%s3\x01 :  %s2",
            "(Terrorist) ",
        ),
        Some(Team::Terrorist) => line("#Cstrike_Chat_T", "(Terrorist) "),
        None => line("#Cstrike_Chat_Spec", "(Spectator) "),
    }
}

/// Sends the line to its receivers in slot order, then to the sender, the server console and the
/// log. The text is cut so that it fits with its format and place.
#[allow(clippy::too_many_arguments)]
fn send(
    state: &GameState,
    actors: &Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    teamonly: bool,
    cmd: &str,
    text: &[u8],
    format: &Format<'_>,
    dead: bool,
    place: Option<&[u8]>,
) {
    // A handler may give other strings than ours: they are cut so that the message stays
    // within the 192 bytes the client takes.
    let client = cut(format.client, MOST_FORMAT);
    let safe = is_safe(eng);
    let place = place.map(|place| first(place, MOST_PLACE, safe));
    let room = TEXT_ROOM.saturating_sub(client.len());
    let room = room.saturating_sub(place.map_or(0, |place| place.len() + 1));
    let text = first(text, room, safe);
    // A newline of a handler's text goes, so that the line has one.
    let text = text.strip_suffix(b"\n").unwrap_or(text);

    let mut body = vec![ent as u8];
    body.extend_from_slice(&client.raw());
    body.extend_from_slice(b"\0\0");
    body.extend_from_slice(text);
    body.extend_from_slice(b"\n\0");
    if let Some(place) = place {
        body.extend_from_slice(place);
        body.push(0);
    }

    let say_text = actors.ids.get(Msg::SayText);
    let is_proxy = eng.ent(ent).is_some_and(|v| v.flags & FL_PROXY != 0);
    let all_hear = is_proxy || eng.cvar_get_float(CvarRef::Name("sv_allchat")) != 0.0;
    for (&receiver, player) in actors.players.iter() {
        // Only a client reads chat, IsNetClient.
        if receiver == ent
            || is_dormant(eng, receiver)
            || !questions::is_net_player(actors.hooks, eng, receiver, player.bot.is_none())
        {
            continue;
        }
        // He has muted the sender.
        if state.map_start_deathmatch && state.voice.has_blocked(receiver, ent) {
            continue;
        }
        let teammate = is_teammate(eng, actors, ent, receiver);
        let reads = match player.ignores_chat {
            IgnoreChat::None => true,
            IgnoreChat::Enemy => teammate,
            IgnoreChat::Team => false,
        };
        if reads && (teammate || !teamonly) && (all_hear || is_dead(eng, receiver) == dead) {
            eng.message(MsgDest::One(receiver), say_text, &body);
        }
    }
    eng.message(MsgDest::One(ent), say_text, &body);

    let Some(sender) = actors.players.get(&ent) else {
        return;
    };
    // This server is always a dedicated one.
    let mut line = format!("{}{}", format.console, sender.netname)
        .raw()
        .into_owned();
    if let Some(place) = place.filter(|_| format.console_has_place) {
        line.extend_from_slice(b" @ ");
        line.extend_from_slice(place);
    }
    line.extend_from_slice(b" : ");
    line.extend_from_slice(text);
    line.push(b'\n');
    eng.server_print(&gs_proto::text::decode(&line));

    if eng.cvar_get_float(CvarRef::Name("mp_logmessages")) != 0.0 {
        let is_dead_player = dead && !sender.spectator;
        let who = crate::log_player(eng, ent, sender);
        let mut line = format!("\"{who}\" {} \"", crate::cmd_argv(cmd, 0))
            .raw()
            .into_owned();
        line.extend_from_slice(text);
        line.extend_from_slice(if is_dead_player {
            &b"\" (dead)\n"[..]
        } else {
            b"\"\n"
        });
        crate::util_log_printf(eng, line);
    }
}

/// The first `max` bytes of `s`, as Q_strlcpy keeps them.
pub(crate) fn cut(s: &str, max: usize) -> std::borrow::Cow<'_, str> {
    gs_proto::text::cut(s, max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::{IN_DUCK, IN_JUMP};
    use crate::double::Double;
    use crate::Game;
    use gs_hooks::surface::{AlertType, GameDll};
    use gs_hooks::{Status, PRIORITY_DEFAULT};
    use std::sync::{Arc, Mutex};

    /// SayText is the 13th user message registered (after VoiceMask and ReqState), from 64.
    const SAY_TEXT: u8 = 76;

    /// A client joins with `jointeam` `slot` and `joinclass 1`, as the engine and
    /// the game do: ClientPutInServer, the two PreThinks of the team select, the two commands,
    /// then the PreThink that spawns the client.
    fn join(game: &mut Game, eng: &mut Double, ent: u16, slot: &str) {
        game.client_put_in_server(eng, ent);
        game.player_pre_think(eng, ent);
        game.player_pre_think(eng, ent);
        assert!(game.client_command(eng, ent, &format!("jointeam {slot}")));
        assert!(game.client_command(eng, ent, "joinclass 1"));
        game.player_pre_think(eng, ent);
        eng.sent.clear();
    }

    /// A game on a server of two clients, with SayText registered.
    fn game(eng: &mut Double) -> Game {
        let mut game = Game::default();
        // Spawn spots for the team counts (TeamFull), in the edicts after the two clients.
        for (ent, class) in [
            (4u16, "info_player_start"),
            (5, "info_player_start"),
            (6, "info_player_deathmatch"),
            (7, "info_player_deathmatch"),
        ] {
            if let Some(v) = eng.ent_mut(ent) {
                v.classname = class.to_string();
            }
            game.key_value(eng, ent, "classname", class);
            game.key_value(eng, ent, "origin", "64 64 64");
            game.spawn(eng, ent);
        }
        game.game_init(eng);
        game.server_activate(eng, 2);
        game
    }

    /// The SayText body for `format` from the entity `ent` with `text`.
    fn want(ent: u8, format: &str, text: &str) -> Vec<u8> {
        [
            &[ent][..],
            format.as_bytes(),
            b"\0",
            b"\0",
            text.as_bytes(),
            b"\0",
        ]
        .concat()
    }

    #[test]
    fn say_hello_from_one_of_two_spawned_clients_reaches_both() {
        let mut eng = Double::new(8);
        let mut game = game(&mut eng);
        join(&mut game, &mut eng, 1, "5");
        join(&mut game, &mut eng, 2, "5");
        eng.now = 1.0;
        assert!(game.client_command(&mut eng, 1, "say hello"));
        // The body is the original one: entindex 1, the format, an empty name, "hello" and a
        // newline.
        let body = want(1, "#Cstrike_Chat_All", "hello\n");
        assert_eq!(
            eng.sent,
            vec![
                (MsgDest::One(2), SAY_TEXT, body.clone()),
                (MsgDest::One(1), SAY_TEXT, body),
            ]
        );
    }

    #[test]
    fn say_team_reaches_only_the_senders_team() {
        let mut eng = Double::new(8);
        let mut game = game(&mut eng);
        join(&mut game, &mut eng, 1, "2");
        join(&mut game, &mut eng, 2, "2");
        join(&mut game, &mut eng, 3, "1");
        eng.now = 1.0;
        assert!(game.client_command(&mut eng, 1, "say_team go"));
        let body = want(1, "#Cstrike_Chat_CT", "go\n");
        assert_eq!(
            eng.sent,
            vec![
                (MsgDest::One(2), SAY_TEXT, body.clone()),
                (MsgDest::One(1), SAY_TEXT, body),
            ]
        );
    }

    /// Nobody is the teammate of a player with no team, whose FL_SPECTATOR makes it no player for
    /// PlayerRelationship.
    #[test]
    fn say_team_from_a_player_with_no_team_reaches_only_itself() {
        let mut eng = Double::new(8);
        let mut game = game(&mut eng);
        game.client_put_in_server(&mut eng, 1);
        game.client_put_in_server(&mut eng, 2);
        join(&mut game, &mut eng, 3, "1");
        eng.now = 1.0;
        assert!(game.client_command(&mut eng, 1, "say_team hi"));
        let body = want(1, "#Cstrike_Chat_Spec", "hi\n");
        assert_eq!(eng.sent, vec![(MsgDest::One(1), SAY_TEXT, body)]);
    }

    /// A dead sender's line goes to the dead only, and it gets its own copy.
    #[test]
    fn a_dead_sender_reaches_only_the_dead() {
        let mut eng = Double::new(8);
        let mut game = game(&mut eng);
        join(&mut game, &mut eng, 1, "1");
        game.client_put_in_server(&mut eng, 2);
        eng.sent.clear();
        eng.now = 1.0;
        assert!(game.client_command(&mut eng, 2, "say hi"));
        let body = want(2, "#Cstrike_Chat_AllDead", "hi\n");
        assert_eq!(eng.sent, vec![(MsgDest::One(2), SAY_TEXT, body)]);
    }

    /// Sends `text` from the first of two players and returns the bodies.
    fn sent(state: &GameState, text: &[u8]) -> Vec<(MsgDest, u8, Vec<u8>)> {
        let mut eng = Double::new(8);
        for ent in [1, 2] {
            eng.ent_mut(ent).expect("an edict").flags |= crate::consts::FL_CLIENT;
        }
        let mut tables = crate::actors::Tables::with_players(&[1, 2]);
        let format = Format {
            client: "#Cstrike_Chat_All",
            console: "",
            console_has_place: false,
        };
        let actors = tables.actors();
        send(
            state, &actors, &mut eng, 1, false, "say", text, &format, false, None,
        );
        eng.sent
    }

    /// A newline that a handler's text ends with is taken off before the line's own.
    #[test]
    fn a_text_that_ends_in_a_newline_is_sent_with_one() {
        let bodies = sent(&GameState::default(), b"hi\n");
        let body = bodies.last().map(|m| m.2.clone());
        assert_eq!(body.expect("the sender's copy")[20..], *b"hi\n\0");
    }

    /// The mute list counts only in a deathmatch game.
    #[test]
    fn without_deathmatch_a_muted_sender_is_still_read() {
        let mut state = GameState::default();
        let mut eng = Double::new(8);
        assert!(state.voice.client_command(&mut eng, 2, "vban", "vban 1"));
        assert_eq!(sent(&state, b"hi").len(), 2);
        state.map_start_deathmatch = true;
        assert_eq!(sent(&state, b"hi").len(), 1);
    }

    #[test]
    fn a_say_with_no_text_sends_nothing() {
        let mut eng = Double::new(8);
        let mut game = game(&mut eng);
        join(&mut game, &mut eng, 1, "1");
        join(&mut game, &mut eng, 2, "1");
        eng.now = 1.0;
        assert!(game.client_command(&mut eng, 1, "say"));
        eng.now = 2.0;
        assert!(game.client_command(&mut eng, 1, "say   "));
        eng.now = 3.0;
        assert!(game.client_command(&mut eng, 1, "say \"\""));
        eng.now = 4.0;
        assert!(game.client_command(&mut eng, 1, "say_team \" \""));
        assert!(eng.sent.is_empty());
    }

    /// The say log line: the sender, `say` or `say_team`, the text, and " (dead)" for a dead sender
    /// whose m_iTeam is not SPECTATOR. A client that has not joined a team is UNASSIGNED and dead,
    /// so it logs " (dead)" with an empty team.
    #[test]
    fn say_and_say_team_log_the_sender_and_dead() {
        let mut eng = Double::new(8);
        let mut game = game(&mut eng);
        for (ent, name, userid) in [(1u16, "Ann", 2), (2, "Bob", 3)] {
            eng.user_ids.insert(ent, userid);
            game.client_user_info_changed(&mut eng, ent, &format!("\\name\\{name}\\"));
        }
        join(&mut game, &mut eng, 1, "1");
        game.client_put_in_server(&mut eng, 2);
        eng.ent_mut(1).expect("client 1").deadflag = crate::player::DEAD_DEAD as u8;
        eng.alerts.clear();

        eng.now = 1.0;
        assert!(game.client_command(&mut eng, 1, "say hi all"));
        eng.now = 2.0;
        assert!(game.client_command(&mut eng, 1, "say_team \"hi team\""));
        assert!(game.client_command(&mut eng, 2, "say hello"));
        let logged: Vec<&str> = eng
            .alerts
            .iter()
            .filter(|(kind, _)| *kind == AlertType::Logged)
            .map(|(_, line)| line.as_str())
            .collect();
        assert_eq!(
            logged,
            [
                "\"Ann<2><STEAM_ID_LAN><TERRORIST>\" say \"hi all\" (dead)\n",
                "\"Ann<2><STEAM_ID_LAN><TERRORIST>\" say_team \"hi team\" (dead)\n",
                "\"Bob<3><STEAM_ID_LAN><>\" say \"hello\" (dead)\n",
            ]
        );
    }

    /// The command gap (0.3 s) and the talk gap (0.66 s) drop the lines in between.
    #[test]
    fn a_line_inside_the_gaps_is_dropped() {
        let mut eng = Double::new(8);
        let mut game = game(&mut eng);
        join(&mut game, &mut eng, 1, "1");
        join(&mut game, &mut eng, 2, "1");
        eng.now = 1.0;
        assert!(game.client_command(&mut eng, 1, "say one"));
        eng.now = 1.2;
        assert!(game.client_command(&mut eng, 1, "say two"));
        eng.now = 1.4;
        assert!(game.client_command(&mut eng, 1, "say three"));
        eng.now = 2.0;
        assert!(game.client_command(&mut eng, 1, "say four"));
        let texts: Vec<&[u8]> = eng.sent.iter().map(|(_, _, b)| &b[..]).collect();
        assert_eq!(
            texts,
            vec![
                &want(1, "#Cstrike_Chat_All", "one\n")[..],
                &want(1, "#Cstrike_Chat_All", "one\n")[..],
                &want(1, "#Cstrike_Chat_All", "four\n")[..],
                &want(1, "#Cstrike_Chat_All", "four\n")[..],
            ]
        );
    }

    /// What `say` with the argument `args` sends to the only client, without the newline, when
    /// the line goes out as the original sends it.
    fn said(args: &str) -> Option<String> {
        said_with("0", args)
    }

    /// The same with `sv_safe_chat` set to `safe`.
    fn said_with(safe: &str, args: &str) -> Option<String> {
        let mut eng = Double::new(8);
        eng.cvar_register("sv_safe_chat", safe, 0);
        let mut game = game(&mut eng);
        join(&mut game, &mut eng, 1, "1");
        eng.now = 1.0;
        assert!(game.client_command(&mut eng, 1, &format!("say {args}")));
        let body = &eng.sent.first()?.2;
        let text = body.strip_prefix(b"\x01#Cstrike_Chat_All\0\0")?;
        let text = text.strip_suffix(b"\n\0")?;
        Some(String::from_utf8_lossy(text).into_owned())
    }

    /// No client reads a text name or a format out of a safe line.
    #[test]
    fn a_safe_line_is_plain_text() {
        let safe = |args| said_with("1", args).unwrap_or_default();
        assert_eq!(
            safe("#Cstrike_TitlesTXT_Terrorists_Win"),
            "\u{ff03}Cstrike_TitlesTXT_Terrorists_Win"
        );
        assert_eq!(
            safe("\"100%l %s1 50%\""),
            "100\u{ff05}l \u{ff05}s1 50\u{ff05}"
        );
        assert_eq!(safe("\"hi there\""), "hi there");
        // The blanks go off both ends, also when something else is taken out.
        assert_eq!(safe("\" \u{3000}x\u{7}y\u{200b} \""), "xy");
        for nothing in ["\" \"", "\u{3000}\u{200b}", "\u{7}"] {
            assert_eq!(said_with("1", nothing), None);
        }
    }

    /// 108 bytes of text fit: a character that would be split goes.
    #[test]
    fn a_safe_line_is_cut_between_characters() {
        let e = "\u{e9}";
        let text = format!("a{}", e.repeat(60));
        assert_eq!(said_with("1", &text), Some(format!("a{}", e.repeat(53))));
        let wide = "\u{ff05}".repeat(36);
        assert_eq!(said_with("1", &"%".repeat(200)), Some(wide));
        assert_eq!(said_with("1", &"a".repeat(300)), Some("a".repeat(108)));
        // 255 bytes are read of a line, which may end inside a character too.
        let text = format!("{}{e}", "\u{80}".repeat(127));
        assert_eq!(said_with("1", &text), None);
    }

    #[test]
    fn the_text_is_cleaned_as_host_say_cleans_it() {
        let cleaned = |args| said(args).unwrap_or_default();
        assert_eq!(cleaned("\"hi there\""), "hi there");
        assert_eq!(cleaned("a%sb 50%"), "a sb 50%");
        assert_eq!(cleaned("100%l"), "100%l");
        assert_eq!(said("\" \""), None);
        // Q_StripUnprintableAndSpace: the spaces at the end stay once something else is taken
        // out, and a blank that is no ASCII one goes at the end only.
        assert_eq!(cleaned("\" x\u{7}y \""), "xy ");
        assert_eq!(cleaned("\u{2026}a\u{1f600}b"), "ab");
        assert_eq!(cleaned("\u{3000}a\u{3000}"), "\u{3000}a");
    }

    /// 128 - 3 - 17 bytes of text, also when that splits a character.
    #[test]
    fn a_long_line_is_cut_to_the_buffer() {
        assert_eq!(said(&"a".repeat(300)), Some("a".repeat(108)));
        let text = format!("a{}", "\u{e9}".repeat(60));
        let cut = String::from_utf8_lossy(&text.as_bytes()[..108]).into_owned();
        assert_eq!(said(&text), Some(cut));
    }

    /// The game DLL gives the UTF-16 scratch space `(strlen + 1) * sizeof(uchar16)`, so an
    /// unprintable character does not make the rest of a chat line disappear.
    #[test]
    fn an_unprintable_character_does_not_cut_the_rest_of_a_long_chat_line() {
        let text = format!("{}\u{7}{}", "a".repeat(52), "b".repeat(52));
        assert_eq!(
            said(&format!("\"{text}\"")),
            Some(text.replace('\u{7}', ""))
        );
    }

    /// The server console has the line too.
    #[test]
    fn the_server_console_shows_the_line() {
        let mut eng = Double::new(8);
        let mut game = game(&mut eng);
        join(&mut game, &mut eng, 1, "2");
        game.client_user_info_changed(&mut eng, 1, "\\name\\Ann");
        eng.prints.clear();
        for (cmd, now) in [("say_team go", 1.0), ("say all", 2.0)] {
            eng.now = now;
            assert!(game.client_command(&mut eng, 1, cmd));
        }
        assert_eq!(
            eng.prints,
            ["(Counter-Terrorist) Ann : go\n", "Ann : all\n"]
        );
    }

    /// `sv_allchat`: the living hear the dead. Its name is kept.
    #[test]
    fn with_allchat_the_living_hear_the_dead() {
        let mut eng = Double::new(8);
        eng.cvar_register("sv_allchat", "1", 0);
        let mut game = game(&mut eng);
        join(&mut game, &mut eng, 1, "1");
        game.client_put_in_server(&mut eng, 2);
        eng.sent.clear();
        eng.now = 1.0;
        assert!(game.client_command(&mut eng, 2, "say hi"));
        let body = want(2, "#Cstrike_Chat_AllDead", "hi\n");
        let to = [1, 2].map(|ent| (MsgDest::One(ent), SAY_TEXT, body.clone()));
        assert_eq!(eng.sent, to);
    }

    /// Free-for-all has no teams: `say_team` is `say`.
    #[test]
    fn say_team_is_for_all_in_free_for_all() {
        let mut eng = Double::new(8);
        eng.cvar_register("mp_freeforall", "1", 0);
        let mut game = game(&mut eng);
        join(&mut game, &mut eng, 1, "1");
        join(&mut game, &mut eng, 2, "2");
        eng.now = 1.0;
        assert!(game.client_command(&mut eng, 1, "say_team hi"));
        let body = want(1, "#Cstrike_Chat_All", "hi\n");
        let to = [2, 1].map(|ent| (MsgDest::One(ent), SAY_TEXT, body.clone()));
        assert_eq!(eng.sent, to);
    }

    /// Logs the arguments of each call of the named hooks.
    fn watch(game: &mut Game) -> Arc<Mutex<Vec<String>>> {
        let log = Arc::new(Mutex::new(Vec::new()));
        let hooks = game.combat_hooks.get_mut().expect("the hooks");
        macro_rules! watch {
            ($hook:ident, |$a:ident| $line:expr) => {
                let seen = log.clone();
                hooks.$hook.on_pre(PRIORITY_DEFAULT, move |_, _, $a| {
                    seen.lock().expect("the log").push($line);
                    Status::Ignored
                });
            };
        }
        watch!(player_spawn, |a| format!("spawn {}", a.player));
        watch!(player_jump, |a| format!("jump {}", a.player));
        watch!(player_duck, |a| format!("duck {}", a.player));
        watch!(player_radio, |a| format!("radio {} {}", a.player, a.msg_id));
        watch!(show_menu, |a| format!("menu {} {}", a.player, a.text));
        watch!(show_vgui_menu, |a| format!("vgui {} {}", a.player, a.menu));
        watch!(send_say_message, |a| format!(
            "say {} {} {}",
            a.player, a.teamonly, a.format
        ));
        log
    }

    fn taken(log: &Mutex<Vec<String>>) -> Vec<String> {
        std::mem::take(&mut *log.lock().expect("the log"))
    }

    /// The paths of a real client into the hooks of say, say_team, the radio, a menu, a jump
    /// and a duck.
    #[test]
    fn what_a_client_does_reaches_the_hooks() {
        let mut eng = Double::new(8);
        let mut game = game(&mut eng);
        let log = watch(&mut game);
        join(&mut game, &mut eng, 1, "2");
        assert!(taken(&log).contains(&"spawn 1".to_string()));
        eng.now = 1.0;
        assert!(game.client_command(&mut eng, 1, "say hello"));
        eng.now = 2.0;
        assert!(game.client_command(&mut eng, 1, "say_team go"));
        assert_eq!(
            taken(&log),
            [
                "say 1 false #Cstrike_Chat_All",
                "say 1 true #Cstrike_Chat_CT"
            ]
        );
        assert!(game.client_command(&mut eng, 1, "radio1"));
        let opened = taken(&log);
        assert!(
            opened.iter().any(|l| l.starts_with("menu 1 ")),
            "{opened:?}"
        );
        assert!(game.client_command(&mut eng, 1, "menuselect 1"));
        let said = taken(&log);
        assert!(said.iter().any(|l| l.starts_with("radio 1 ")), "{said:?}");
        assert!(game.client_command(&mut eng, 1, "chooseteam"));
        let chosen = taken(&log);
        assert!(
            chosen.iter().any(|l| l.starts_with("vgui 1 ")),
            "{chosen:?}"
        );
        for (button, want) in [(IN_JUMP, "jump 1"), (IN_DUCK, "duck 1")] {
            let v = eng.ent_mut(1).expect("an edict");
            v.button = button;
            game.player_pre_think(&mut eng, 1);
            assert!(taken(&log).contains(&want.to_string()), "{want}");
        }
    }
}
