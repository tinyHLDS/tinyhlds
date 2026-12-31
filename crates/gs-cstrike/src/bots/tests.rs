//! Bots on a game with no engine: the profiles, the join, the rounds and the commands.

use gs_hooks::surface::{CvarRef, EngineApi, GameDll, MsgDest};

use super::body::Morale;
use super::events::Deed;
use super::host::World;
use super::mind::Minds;
use super::path::{approach_points, find_approach_points};
use super::profile::{BotProfile, Difficulty, ProfileManager, ProfileTeam};
use super::senses::Body;
use crate::actors::Actors;
use crate::double::Double;
use crate::player::{Msg, Team};
use crate::Game;

/// Registers the cvars of the bots and turns them on, as a server with `bot_enable 1` does.
pub(crate) fn allow_bots(game: &mut Game, eng: &mut Double) {
    game.game_init(eng);
    game.state.bots.cvars = super::register_cvars(eng, true);
}

const FILE: &str = "BotProfile.db";

fn parse(text: &str) -> (ProfileManager, Double) {
    let mut eng = Double::new(8);
    eng.files.insert(FILE.to_string(), text.as_bytes().to_vec());
    let mut profiles = ProfileManager::default();
    profiles.init(&mut eng, FILE, true);
    (profiles, eng)
}

#[test]
fn a_profile_takes_what_its_templates_change_and_then_its_own_lines() {
    let text = "
        Skin Blue Model = bluey End
        Default Skill = 50 Teamwork = 75 Difficulty = EASY End
        Template Rifle WeaponPreference = m4a1 WeaponPreference = ak47 VoicePitch = 90 End
        Template Elite Skill = 100 Difficulty = HARD+EXPERT ReactionTime = 0.2 End
        Rifle Ann WeaponPreference = awp Team = CT End
        rifle+ELITE \"Bob B\" Skin = blue AttackDelay = 1.5 VoiceBank = deep.db End
        Elite Cid Skin = 3 WeaponPreference = none Nonsense = 1 End";
    let (profiles, eng) = parse(text);
    let [ann, bob, cid] = profiles.profiles() else {
        panic!("three bots, got {:?}", profiles.profiles());
    };
    assert_eq!(
        **ann,
        BotProfile {
            name: "Ann".to_string(),
            skill: 0.5,
            teamwork: 0.75,
            weapon_preference: vec![crate::weapons::alias::alias_to_weapon_id("awp")],
            voice_pitch: 90,
            difficulty: 1,
            teams: ProfileTeam::Ct,
            prefers_silencer: ann.prefers_silencer,
            ..BotProfile::default()
        }
    );
    assert_eq!(
        (bob.name.as_str(), bob.skill, bob.voice_pitch),
        ("Bob B", 1.0, 90)
    );
    assert_eq!((bob.difficulty, bob.reaction_time), (0b1100, 0.2 - 0.1));
    assert_eq!(bob.weapon_preference.len(), 2);
    assert_eq!(profiles.custom_skin_model(bob.skin), Some("bluey"));
    assert_eq!(
        profiles.custom_skin_file(bob.skin),
        Some("models/player/bluey/bluey.mdl")
    );
    assert_eq!(profiles.voice_banks()[bob.voice_bank], "deep.db");
    assert_eq!((cid.skin, cid.weapon_preference.len()), (3, 0));
    assert_eq!(
        eng.prints,
        ["Error parsing BotProfile.db - unknown attribute 'Nonsense'\n"]
    );
}

#[test]
fn a_broken_file_keeps_the_profiles_before_the_error() {
    for (rest, error) in [
        (
            "Nobody Bob End",
            " 'BotProfile.db' - invalid template reference 'Nobody'",
        ),
        ("Rifle", " 'BotProfile.db' - expected name"),
        ("Rifle Bob Skill 5 End", " BotProfile.db - expected '='"),
        (
            "Rifle Bob Skill =",
            " BotProfile.db - expected attribute value",
        ),
        ("Rifle Bob", " BotProfile.db - expected 'End'"),
        ("Skin", " BotProfile.db - expected skin name"),
        ("Skin Red = red End", " BotProfile.db - expected 'Model'"),
        ("Skin Red Model = red", " BotProfile.db - expected 'End'"),
    ] {
        let (profiles, eng) = parse(&format!("Template Rifle End Rifle Ann End {rest}"));
        let names: Vec<&str> = profiles
            .profiles()
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(names, ["Ann"], "{rest}");
        assert_eq!(eng.prints, [format!("Error parsing{error}\n")], "{rest}");
    }
}

#[test]
fn a_random_profile_is_free_of_the_right_level_and_of_the_right_team() {
    let (profiles, mut eng) = parse(
        "Template Easy Difficulty = EASY End
        Easy Ann End Easy Bob Team = T End Easy Cid Team = CT End",
    );
    let mut pick = |level, team, taken: &[&str]| {
        let taken = |name: &str| taken.contains(&name);
        let found = profiles.random_profile(&mut eng, level, team, taken);
        found.map(|p| p.name.clone())
    };
    let (easy, t) = (Difficulty::Easy, ProfileTeam::Terrorist);
    for _ in 0..20 {
        assert_ne!(pick(easy, t, &[]).as_deref(), Some("Cid"), "a CT");
        assert_eq!(pick(easy, t, &["Ann"]).as_deref(), Some("Bob"));
    }
    assert_eq!(pick(easy, t, &["Ann", "Bob"]), None);
    assert_eq!(pick(Difficulty::Expert, ProfileTeam::Any, &[]), None);
}

/// A server with bots, eight slots and four spots for each team, and a bomb target.
struct Server {
    game: Game,
    eng: Double,
}

/// The first of the edicts that hold the spots.
const FIRST_SPOT: u16 = 20;

impl Server {
    /// `cvars` is the server's configuration. Bots need no human here (`bot_join_after_player`).
    fn start(profiles: Option<&str>, cvars: &[(&str, &str)]) -> Server {
        Server::start_with(profiles, cvars, &[])
    }

    fn start_with(
        profiles: Option<&str>,
        cvars: &[(&str, &str)],
        files: &[(&str, &[u8])],
    ) -> Server {
        let (mut game, mut eng) = (Game::default(), Double::new(64));
        eng.map = "test".to_string();
        for &(name, data) in files {
            eng.files.insert(name.to_string(), data.to_vec());
        }
        if let Some(text) = profiles {
            eng.files.insert(FILE.to_string(), text.as_bytes().to_vec());
        }
        allow_bots(&mut game, &mut eng);
        eng.cvar_set_string(CvarRef::Name("bot_join_after_player"), "0");
        for (name, value) in cvars {
            eng.cvar_set_string(CvarRef::Name(name), value);
        }
        for n in 0..8 {
            let classes = ["info_player_deathmatch", "info_player_start"];
            let (ent, class) = (FIRST_SPOT + n, classes[usize::from(n / 4)]);
            let origin = format!("{} {} 0", 100 * (n % 4), 1000 * (n / 4));
            eng.ent_mut(ent).expect("a free edict").classname = class.to_string();
            game.key_value(&mut eng, ent, "classname", class);
            game.key_value(&mut eng, ent, "origin", &origin);
            game.spawn(&mut eng, ent);
        }
        let bomb_target = FIRST_SPOT + 8;
        eng.ent_mut(bomb_target).expect("a free edict").classname = "info_bomb_target".to_string();
        game.spawn(&mut eng, bomb_target);
        game.state.bots.construct(&mut eng);
        eng.prints.clear();
        game.server_activate(&mut eng, 8);
        Server { game, eng }
    }

    /// Runs the frames from now to `end`, ten a second, and the kicks the game asks for.
    fn run(&mut self, end: f32) {
        while self.eng.now < end {
            let now = self.eng.now + 0.1;
            self.eng.set_time(now);
            self.game.start_frame(&mut self.eng);
            while self.game.next_player_move(&mut self.eng).is_some() {}
            for ent in 1..=8 {
                if self.game.players.contains_key(&ent) {
                    self.game.player_pre_think(&mut self.eng, ent);
                }
            }
            self.kick();
        }
    }

    /// What the engine does with the `kick` commands. Returns the names.
    fn kick(&mut self) -> Vec<String> {
        let lines = std::mem::take(&mut self.eng.server_cmds);
        let names = lines.iter().filter_map(|line| {
            let name = line.strip_prefix("kick \"")?.strip_suffix("\"\n")?;
            Some(name.to_string())
        });
        let names: Vec<String> = names.collect();
        for name in &names {
            let mut players = self.game.players.iter();
            let (&ent, _) = players.find(|(_, p)| p.netname == *name).expect("in game");
            self.game.client_disconnect(&mut self.eng, ent);
            self.eng.ent_mut(ent).unwrap().netname.clear();
        }
        names
    }

    fn human(&mut self, ent: u16, team: &str) {
        let name = format!("human {ent}");
        self.eng.ent_mut(ent).unwrap().netname.clone_from(&name);
        self.eng.ent_mut(ent).unwrap().flags = crate::player::FL_CLIENT;
        self.game.names.insert(ent, name);
        self.game.client_put_in_server(&mut self.eng, ent);
        self.game.player_pre_think(&mut self.eng, ent);
        self.game.player_pre_think(&mut self.eng, ent);
        let command = format!("jointeam {team}");
        assert!(self.game.client_command(&mut self.eng, ent, &command));
        assert!(self.game.client_command(&mut self.eng, ent, "joinclass 1"));
        self.game.player_pre_think(&mut self.eng, ent);
    }

    fn give(&mut self, ent: u16, classname: &str) {
        let Game {
            state,
            ids,
            rules,
            players,
            ..
        } = &mut self.game;
        let eng = &mut self.eng;
        crate::weapons::inventory::give_named_item(
            state,
            eng,
            ids,
            rules,
            players,
            ent,
            classname,
            &Default::default(),
        );
    }

    fn primary(&self, ent: u16) -> u16 {
        self.game.players[&ent].items[1].expect("a primary")
    }

    fn command(&mut self, args: &[&str]) -> bool {
        self.eng.prints.clear();
        self.game.console_command(&mut self.eng, args)
    }

    fn bots(&self) -> Vec<(u16, &str, Option<Team>)> {
        let players = self.game.players.iter().filter(|(_, p)| p.bot.is_some());
        players
            .map(|(&ent, p)| (ent, p.netname.as_str(), p.team))
            .collect()
    }

    fn quota(&self) -> f32 {
        self.eng.cvar_get_float(CvarRef::Name("bot_quota"))
    }

    fn lives(&self, ent: u16) -> bool {
        super::util::is_alive(&self.eng, ent)
    }

    fn world(&mut self) -> World<'_> {
        let Game {
            state,
            players,
            rules,
            ids,
            combat_hooks,
            ..
        } = &mut self.game;
        let hooks = combat_hooks.get_mut().expect("no panic holds it");
        World {
            state,
            actors: Actors {
                players,
                rules,
                ids,
                hooks,
            },
            eng: &mut self.eng,
        }
    }
}

/// Eight easy bots with the names A to H.
fn eight() -> String {
    let bots = ('A'..='H').map(|name| format!("Easy {name} End\n"));
    format!(
        "Template Easy Difficulty = EASY End\n{}",
        bots.collect::<String>()
    )
}

#[test]
fn the_quota_brings_one_bot_at_a_time_and_they_fill_the_teams_evenly() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "4")]);
    server.run(0.15);
    assert_eq!(server.bots().len(), 1, "one look at the quota, one bot");
    server.run(8.0);
    let bots = server.bots();
    assert_eq!(bots.len(), 4);
    for team in [Team::Terrorist, Team::CounterTerrorist] {
        let members = bots.iter().filter(|bot| bot.2 == Some(team));
        assert_eq!(members.count(), 2, "{bots:?}");
    }
    for &(ent, name, _) in &bots {
        assert!(server.lives(ent), "{name} spawned");
        assert!(server
            .eng
            .key_sets
            .contains(&(ent, "*bot".to_string(), "1".to_string())));
    }
    server.eng.cvar_set_float(CvarRef::Name("bot_quota"), 1.0);
    server.run(10.0);
    assert_eq!(server.bots().len(), 1, "the others were kicked");
}

/// CCSBot::Spawn runs in the Spawn of ClientPutInServer, so the draws of the bot's reset come
/// before the `#Game_connected` text at its end.
#[test]
fn a_bot_draws_its_spawn_before_it_is_announced() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "1")]);
    server.run(0.15);
    let (_, name, _) = server.bots()[0];
    let text = crate::player::hud::text_msg_body(1, "#Game_connected", &[name]);
    let sent = &server.eng.sent;
    let at = sent.iter().position(|m| m.2 == text).expect("announced");
    let draws = &server.eng.sent_draws;
    assert!(draws[at] > draws[at - 1], "{draws:?}");
}

#[test]
fn a_bot_that_nobody_steers_sends_an_empty_move_thirty_times_a_second() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "1")]);
    server.run(1.0);
    let (ent, _, _) = server.bots()[0];
    let (start, mut moves) = (server.eng.now, Vec::new());
    for frame in 1..=100 {
        server.eng.set_time(start + frame as f32 * 0.01);
        server.game.start_frame(&mut server.eng);
        while let Some(cmd) = server.game.next_player_move(&mut server.eng) {
            moves.push(cmd);
        }
    }
    assert!((24..=31).contains(&moves.len()), "{} moves", moves.len());
    for cmd in moves {
        assert_eq!((cmd.ent, cmd.buttons, cmd.impulse), (ent, 0, 0));
        assert_eq!((cmd.forwardmove, cmd.sidemove, cmd.upmove), (0.0, 0.0, 0.0));
        assert!((33..=50).contains(&cmd.msec), "{} ms", cmd.msec);
    }
}

/// The most bots that send a move in one frame of a thousand a second, over the half second
/// after a round has spawned them all.
fn most_moves_in_a_frame(is_high_rate: bool) -> usize {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "7")]);
    server.eng.is_high_rate = is_high_rate;
    server.run(6.0);
    let bots: Vec<u16> = server.bots().iter().map(|bot| bot.0).collect();
    assert_eq!(bots.len(), 7);
    for &ent in &bots {
        let (state, mut actors) = server.game.split();
        super::body::spawn(state, &mut actors, &mut server.eng, ent);
    }
    let (start, mut most, mut all) = (server.eng.now, 0, 0);
    for frame in 1..=500 {
        server.eng.set_time(start + frame as f32 * 0.001);
        server.game.start_frame(&mut server.eng);
        let mut moves = 0;
        while server.game.next_player_move(&mut server.eng).is_some() {
            moves += 1;
        }
        (most, all) = (most.max(moves), all + moves);
    }
    assert!((7 * 13..=7 * 15).contains(&all), "{all} moves");
    most
}

#[test]
fn bots_that_spawn_together_think_in_different_frames_at_a_high_rate_only() {
    assert_eq!(most_moves_in_a_frame(false), 7);
    assert_eq!(most_moves_in_a_frame(true), 1);
}

#[test]
fn fill_mode_makes_room_for_humans_and_match_mode_follows_them() {
    let cvars = [("bot_quota", "4"), ("bot_quota_mode", "fill")];
    let mut server = Server::start(Some(&eight()), &cvars);
    server.run(2.0);
    assert_eq!(server.bots().len(), 4);
    server.human(8, "1");
    server.run(4.0);
    assert_eq!(server.bots().len(), 3, "four players with the human");
    server
        .eng
        .cvar_set_string(CvarRef::Name("bot_quota_mode"), "match");
    server.eng.cvar_set_float(CvarRef::Name("bot_quota"), 2.0);
    server.run(6.0);
    assert_eq!(server.bots().len(), 2, "two bots for each human");
}

/// BotManager::MaintainBotQuota: 5/3 of a bot for each of three humans is a little less than five.
#[test]
fn match_mode_cuts_the_number_of_bots_before_it_is_rounded() {
    let cvars = [
        ("bot_quota", "1.6666666"),
        ("bot_quota_mode", "match"),
        ("bot_auto_vacate", "0"),
        ("mp_limitteams", "0"),
    ];
    let mut server = Server::start(Some(&eight()), &cvars);
    for human in 6..=8 {
        server.human(human, "1");
    }
    server.run(6.0);
    assert_eq!(server.bots().len(), 4);
}

#[test]
fn bots_wait_for_a_human_unless_the_cvar_says_otherwise() {
    let cvars = [("bot_quota", "2"), ("bot_join_after_player", "1")];
    let mut server = Server::start(Some(&eight()), &cvars);
    server.run(3.0);
    assert!(server.bots().is_empty());
    server.human(8, "1");
    server.run(5.0);
    assert_eq!(server.bots().len(), 2);
}

#[test]
fn a_bot_leaves_a_full_team_that_a_human_picks() {
    let cvars = [
        ("bot_quota", "7"),
        ("mp_limitteams", "0"),
        ("bot_join_team", "T"),
    ];
    let mut server = Server::start(Some(&eight()), &cvars);
    server.run(4.0);
    let terrorists = server.bots().len();
    assert_eq!(terrorists, 4, "as many as the spots of the team");
    server.human(8, "1");
    assert_eq!(server.kick().len(), 1);
    assert_eq!(server.bots().len(), terrorists - 1);
    assert_eq!(server.game.players[&8].team, Some(Team::Terrorist));
}

#[test]
fn bot_kill_kills_without_a_lost_frag_and_bot_kick_lowers_the_quota() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "3")]);
    server.run(2.0);
    let (first, name) = (server.bots()[0].0, server.bots()[0].1.to_string());
    assert!(server.command(&["bot_kill", &name]));
    assert!(!server.lives(first));
    assert_eq!(server.eng.ent(first).unwrap().frags, 0.0);
    assert_eq!(server.game.players[&first].deaths, 1);
    let living = server
        .bots()
        .iter()
        .filter(|bot| server.lives(bot.0))
        .count();
    assert_eq!(living, 2);

    assert!(server.command(&["bot_kick", &name]));
    assert_eq!((server.kick(), server.quota()), (vec![name], 2.0));
    assert!(server.command(&["bot_kick"]));
    assert_eq!((server.kick().len(), server.quota()), (2, 0.0));
}

/// A bot is a spectator for the engine from its joining to its first spawn.
#[test]
fn bots_mimic_the_commands_of_a_human_once_they_have_spawned() {
    let mut server = Server::start(
        Some(&eight()),
        &[("bot_quota", "2"), ("mp_limitteams", "0")],
    );
    server.run(4.0);
    let [first, second] = [0, 1].map(|i| server.bots()[i].0);
    server.human(8, "2");
    let flags = &mut server.eng.ent_mut(second).unwrap().flags;
    *flags |= crate::consts::FL_SPECTATOR;
    server.eng.cvar_set_float(CvarRef::Name("bot_mimic"), 8.0);
    server.eng.sent.clear();
    server.game.client_command(&mut server.eng, 8, "foo");
    let sent = |ent| server.eng.sent.iter().any(|m| m.0 == MsgDest::One(ent));
    assert_eq!([8, first, second].map(sent), [true, true, false]);
}

#[test]
fn a_bot_ends_its_voice_and_the_carrier_leaves_the_score_with_the_bomb() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "3")]);
    server.game.ids = crate::player::usermsg::link(&mut server.eng);
    // Past the restart of the round that the first bot of the second team brings.
    server.run(8.0);
    let ids = &server.game.ids;
    let (voice, score) = (ids.get(Msg::BotVoice), ids.get(Msg::ScoreAttrib));
    let carrier = server.game.players.iter().find(|(_, p)| p.has_c4);
    let carrier = *carrier.expect("a bot has the bomb").0;
    let name = server.game.players[&carrier].netname.clone();
    let other = server.game.players.keys().find(|&&ent| ent != carrier);
    let other = *other.expect("another bot");

    server.eng.sent.clear();
    assert!(server.command(&["bot_kick", &name]));
    server.kick();
    // The one that leaves is told nothing.
    let to_it = (MsgDest::One(carrier), score);
    assert!(!server.eng.sent.iter().any(|m| (m.0, m.1) == to_it));
    let about_it = server.eng.sent.iter().filter_map(|(dest, id, body)| {
        let state = *id == score && *dest == MsgDest::One(other);
        (body[0] == carrier as u8 && state || *id == voice).then_some((*id, body[..].to_vec()))
    });
    let ent = carrier as u8;
    // Dead with the bomb, then dead.
    let expected = [
        (score, vec![ent, 3]),
        (score, vec![ent, 1]),
        (voice, vec![0, ent]),
    ];
    assert_eq!(about_it.collect::<Vec<_>>(), expected);
}

/// The engine tells the game of a new bot's userinfo at once, and the player that left is still on
/// the edict then: its model replaces the new "gordon". A bot that left leaves a new player, which
/// is "urban".
#[test]
fn a_bot_in_the_slot_of_one_that_left_has_its_model_first() {
    let mut server = Server::start_with(Some(&eight()), &[], &[("maps/test.nav", &mesh("", ""))]);
    let models = |server: &mut Server| -> Vec<String> {
        server.eng.key_sets.clear();
        assert!(server.command(&["bot_add_t"]));
        let sets = server.eng.key_sets.iter();
        let models = sets.filter(|(ent, key, _)| *ent == 1 && key == "model");
        models.map(|(_, _, model)| model.clone()).collect()
    };
    let first = models(&mut server);
    assert_ne!(first.first().map(String::as_str), Some("urban"));
    assert!(server.command(&["bot_kick"]));
    server.kick();
    let second = models(&mut server);
    assert_eq!(second[0], "urban", "{second:?}");
}

#[test]
fn bot_about_is_shown_to_those_the_listeners_call_net_clients() {
    for denied in [false, true] {
        let mut server = Server::start(Some(&eight()), &[]);
        server.human(8, "1");
        if denied {
            server
                .game
                .combat_hooks_mut()
                .is_net_client
                .on_pre(gs_hooks::PRIORITY_DEFAULT, |_, _, _| {
                    gs_hooks::Status::Supercede(false)
                });
        }
        server.eng.sent.clear();
        assert!(server.command(&["bot_about"]));
        assert_eq!(server.eng.sent.is_empty(), denied);
    }
}

#[test]
fn bot_add_takes_a_team_or_a_name_and_raises_the_quota() {
    let mut server = Server::start_with(
        Some(&eight()),
        &[("bot_prefix", "[bot]")],
        &[("maps/test.nav", &mesh("", ""))],
    );
    assert!(server.command(&["bot_add_ct", "c"]));
    let ct = Some(Team::CounterTerrorist);
    assert_eq!(server.bots(), [(1, "[bot] C", ct)]);
    assert_eq!(server.quota(), 1.0);
    for (name, error) in [
        ("C", "Error - C is already in the game.\n"),
        ("Zoe", "Error - no profile for 'Zoe' exists.\n"),
    ] {
        assert!(server.command(&["bot_add", name]));
        assert_eq!(server.eng.prints, [error]);
    }
    assert_eq!((server.bots().len(), server.quota()), (1, 1.0));
}

#[test]
fn bot_knives_only_and_bot_all_weapons_set_the_allowed_classes() {
    let mut server = Server::start(Some(&eight()), &[]);
    let allowed = |server: &Server| {
        ["pistols", "rifles", "snipers", "grenades"].map(|class| {
            server
                .eng
                .cvar_get_float(CvarRef::Name(&format!("bot_allow_{class}")))
        })
    };
    for (command, expected) in [
        ("bot_knives_only", [0.0, 0.0, 0.0, 0.0]),
        ("bot_snipers_only", [1.0, 0.0, 1.0, 0.0]),
        ("bot_pistols_only", [1.0, 0.0, 0.0, 0.0]),
        ("bot_all_weapons", [1.0; 4]),
    ] {
        assert!(server.command(&[command]));
        assert_eq!(allowed(&server), expected, "{command}");
    }
}

/// GiveNamedItemEx: a bot that may not have the pistol of its team gets no ammo for it, and the
/// pistol does not stay in the map.
#[test]
fn a_bot_with_knives_only_starts_without_pistol_and_ammo() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "1")]);
    // worldspawn precaches the weapons, so the registry knows the ammo.
    server.eng.ent_mut(0).unwrap().classname = "worldspawn".to_string();
    server
        .game
        .key_value(&mut server.eng, 0, "classname", "worldspawn");
    server.game.spawn(&mut server.eng, 0);
    assert!(server.command(&["bot_knives_only"]));
    server.run(6.0);
    let player = &server.game.players[&1];
    assert!(player.active.is_some(), "it has its knife");
    for name in ["9mm", "45ACP"] {
        let slot = server.game.state.registry.ammo_index(Some(name));
        assert_eq!(player.ammo[slot as usize], 0, "{name}");
    }
    for pistol in ["weapon_glock18", "weapon_usp"] {
        let mut left = (1..200).filter_map(|ent| server.eng.ent(ent));
        assert!(!left.any(|v| v.classname == pistol && v.flags & crate::consts::FL_KILLME == 0));
    }
}

/// CCSBotManager::IsWeaponUseable: each `bot_allow_` cvar keeps the bots from the armoury items of
/// its class and from no other.
#[test]
fn each_allow_cvar_refuses_the_armoury_items_of_its_class() {
    const CLASSES: [(&str, &[i32]); 8] = [
        // MP5NAVY, TMP, P90, MAC10, UMP45.
        ("sub_machine_guns", &[0, 1, 2, 3, 23]),
        // AK47, SG552, M4A1, AUG, FAMAS, GALIL.
        ("rifles", &[4, 5, 6, 7, 20, 22]),
        // SCOUT, G3SG1, AWP, SG550.
        ("snipers", &[8, 9, 10, 21]),
        // M3, XM1014.
        ("shotguns", &[11, 12]),
        // M249.
        ("machine_guns", &[13]),
        // FLASHBANG, HEGRENADE, SMOKEGRENADE.
        ("grenades", &[14, 15, 18]),
        // SHIELD.
        ("shield", &[19]),
        // GLOCK18, USP, ELITE, FIVESEVEN, P228, DEAGLE.
        ("pistols", &[24, 25, 26, 27, 28, 29]),
    ];
    let mut server = Server::start(Some(&eight()), &[]);
    for (class, items) in CLASSES {
        let name = format!("bot_allow_{class}");
        server.eng.cvar_set_float(CvarRef::Name(&name), 0.0);
        let bots = &server.game.state.bots;
        let refused = (0..30).filter(|&item| !bots.is_armoury_useable(&server.eng, item));
        assert_eq!(refused.collect::<Vec<_>>(), items, "{name}");
        server.eng.cvar_set_float(CvarRef::Name(&name), 1.0);
    }
}

#[test]
fn without_profiles_the_quota_gives_up() {
    let mut server = Server::start(None, &[("bot_quota", "2")]);
    server.run(2.0);
    assert!(server.bots().is_empty());
    assert_eq!(server.quota(), 0.0);
    let text = "All bot profiles at this difficulty level are in use.\n";
    assert!(server
        .eng
        .prints
        .ends_with(&[text.to_string(), text.to_string()]));
}

/// ADD_SERVER_COMMAND at the start, and those when the game rules make the bot manager.
#[test]
fn the_game_adds_each_command_that_it_runs() {
    let (mut game, mut eng) = (Game::default(), Double::new(64));
    allow_bots(&mut game, &mut eng);
    let mut names = std::mem::take(&mut eng.commands);
    names.sort();
    assert_eq!(
        names,
        ["endround", "game", "perf_test", "print_ent", "swapteams"]
    );
    game.state.bots.construct(&mut eng);
    assert_eq!(eng.commands.len(), 12);
    names.append(&mut eng.commands);
    game.server_activate(&mut eng, 8);
    for name in &names {
        assert!(game.console_command(&mut eng, &[name]), "{name}");
    }
}

#[test]
fn a_server_without_bots_has_none_of_their_commands() {
    let (mut game, mut eng) = (Game::default(), Double::new(64));
    game.game_init(&mut eng);
    game.server_activate(&mut eng, 8);
    game.state.bots.construct(&mut eng);
    assert!(!eng.commands.iter().any(|name| name == "bot_add"));
    assert!(!game.console_command(&mut eng, &["bot_add"]));
    assert!(!eng.registered.iter().any(|(name, _)| name == "bot_quota"));
}

/// The global nav loader prints its malformed-file errors on each attempt.  The manager adds
/// its explanation only on its allowed-bots attempt; the hostage call is global.
#[test]
fn an_improved_hostage_nav_load_reports_each_global_attempt() {
    let invalid = vec![0; 3];
    let mut bad_version = gs_nav::NAV_MAGIC_NUMBER.to_le_bytes().to_vec();
    bad_version.extend((gs_nav::NAV_VERSION + 1).to_le_bytes());

    for (bots, file, expected) in [
        (
            false,
            invalid.as_slice(),
            vec!["ERROR: Invalid navigation file 'maps\\test.nav'.\n"],
        ),
        (
            false,
            bad_version.as_slice(),
            vec!["ERROR: Unknown navigation file version.\n"],
        ),
        (
            true,
            invalid.as_slice(),
            vec![
                "ERROR: Invalid navigation file 'maps\\test.nav'.\n",
                "ERROR: Failed to load 'maps/test.nav' file navigation map!\n",
                "\tInvalid navigation file format.\n",
                "\tTry regenerating it using the command: bot_nav_analyze\n",
                "ERROR: Invalid navigation file 'maps\\test.nav'.\n",
            ],
        ),
        (
            true,
            bad_version.as_slice(),
            vec![
                "ERROR: Unknown navigation file version.\n",
                "ERROR: Failed to load 'maps/test.nav' file navigation map!\n",
                "\tBad navigation file version.\n",
                "\tTry regenerating it using the command: bot_nav_analyze\n",
                "ERROR: Unknown navigation file version.\n",
            ],
        ),
    ] {
        let (mut game, mut eng) = (Game::default(), Double::new(64));
        eng.map = "test".to_string();
        eng.files.insert("maps/test.nav".to_string(), file.to_vec());
        eng.cvar_register("hostage_ai_enable", "1", 0);
        if bots {
            allow_bots(&mut game, &mut eng);
        } else {
            game.game_init(&mut eng);
        }
        eng.prints.clear();

        game.server_activate(&mut eng, 8);

        assert_eq!(eng.prints, expected, "bots={bots}, file={file:?}");
    }
}

/// A missing nav file has no global-loader diagnostic, so an improved hostage without bots has no
/// console output.
#[test]
fn an_improved_hostage_without_bots_quietly_loads_a_missing_nav_mesh() {
    let (mut game, mut eng) = (Game::default(), Double::new(64));
    eng.cvar_register("hostage_ai_enable", "1", 0);
    game.game_init(&mut eng);
    eng.prints.clear();

    game.server_activate(&mut eng, 8);

    assert!(
        eng.prints.is_empty(),
        "the hostage-only load must not report the missing map.nav: {:?}",
        eng.prints
    );
}

#[test]
fn a_bot_that_died_starts_the_next_round_less_sure_of_itself() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "2")]);
    server.run(6.0);
    let (dead, living) = (server.bots()[0].0, server.bots()[1].0);
    let morale = |server: &Server, ent| server.game.players[&ent].bot.as_ref().unwrap().morale;
    let before = morale(&server, living);
    let name = server.bots()[0].1.to_string();
    server.command(&["bot_kill", &name]);
    server.run(16.0);
    assert!(server.lives(dead), "a new round");
    assert_eq!(before, Morale::Positive);
    assert_eq!(morale(&server, living), Morale::Good, "it won");
    assert_eq!(
        morale(&server, dead),
        Morale::Negative,
        "it lost, and it died"
    );
}

/// A server with two bots, whose scripts get `lua` added at the end of the last one.
fn scripted(lua: &str) -> Server {
    let think = include_str!("../../../../lua/bots/think.lua");
    let think = format!("{think}\n{lua}\n");
    let files: &[(&str, &[u8])] = &[("bots/think.lua", think.as_bytes())];
    Server::start_with(Some(&eight()), &[("bot_quota", "2")], files)
}

/// What each bot sends in the second after `server.eng.now`: how many commands press `button`.
fn presses(server: &mut Server, button: u16) -> [usize; 2] {
    let mut count = [0; 2];
    let end = server.eng.now + 1.0;
    while server.eng.now < end {
        let now = server.eng.now + 0.05;
        server.eng.set_time(now);
        server.game.start_frame(&mut server.eng);
        while let Some(cmd) = server.game.next_player_move(&mut server.eng) {
            count[usize::from(cmd.ent != 1)] += usize::from(cmd.buttons & button != 0);
        }
    }
    count
}

/// A bot that hears of a death asks whether the killer is a bot, of a friend's death and of an
/// enemy's.
#[test]
fn a_bot_asks_whether_who_killed_is_a_bot() {
    let mut server = scripted(
        "local asked = false
        bots.think = function()
            if asked or me.slot ~= 1 or me.time < 6.2 then return end
            asked = true
            host.is_visible = function() return true end
            -- a teammate killed by a teammate, then an enemy killed by one
            bots.player_died(bit.bor(2, bit.lshift(2, 8), 0x30000))
            bots.player_died(bit.bor(2, bit.lshift(2, 8), 0x20000))
            error('both deaths heard', 0)
        end",
    );
    server.run(6.5);
    let said = server.eng.prints.join("");
    assert!(said.contains("both deaths heard"), "{said}");
}

/// Both bots hold the button of a bullet, which no mind does on an empty map, and from
/// second 4.2 on the first one runs `fault` in its think.
fn with_fault(fault: &str) -> Server {
    let mut server = scripted(&format!(
        "local bots = ...
        bots.think = function()
            if bots.me.slot == 1 and bots.me.time > 4.2 then {fault} end
            bots.body.buttons = 1
        end"
    ));
    server.run(3.0);
    assert_eq!(server.bots().len(), 2);
    let before = presses(&mut server, 1);
    assert!(before[0] > 10 && before[1] > 10, "{before:?}");
    server.eng.prints.clear();
    let after = {
        server.run(4.3);
        presses(&mut server, 1)
    };
    assert_eq!(after[0], 0, "the mind that failed presses nothing");
    assert!(after[1] > 10, "the other one goes on: {after:?}");
    server
}

#[test]
fn a_mind_with_an_error_stops_alone_and_says_once_why() {
    let server = with_fault("local none; none.x = 1");
    let [error] = &server.eng.prints[..] else {
        panic!("one error, got {:?}", server.eng.prints);
    };
    assert!(
        error.starts_with("ERROR: the bots' scripts failed: bots/think.lua:"),
        "{error}"
    );
    assert!(error.contains("stack traceback:"), "{error}");
}

#[test]
fn a_mind_that_hangs_is_stopped_and_the_server_goes_on() {
    let hangs = [
        "local n = 0 while true do n = n + 1 end",
        "while true do pcall(function() while true do end end) end",
        "while true do coroutine.wrap(function() pcall(function() while true do end end) end)() end",
    ];
    // Interpreted at first, and then a loop of machine code.
    for (hang, jit) in hangs.map(|hang| [(hang, ""), (hang, "jit.off()")]).concat() {
        let server = with_fault(&format!("{jit} {hang}"));
        let [error] = &server.eng.prints[..] else {
            panic!("one error, got {:?}", server.eng.prints);
        };
        assert!(error.contains("deadline"), "{error}");
    }
}

/// LuaJIT runs its handler without hooks, so one that hangs could not be stopped.
#[test]
fn scripts_have_no_xpcall() {
    let server = with_fault("error(type(xpcall))");
    assert!(
        server.eng.prints[0].contains("nil"),
        "{:?}",
        server.eng.prints
    );
}

/// Calls every function of the scripts with what a wrong script can pass, also in the fields
/// of the body.
#[test]
fn a_script_may_pass_anything_to_the_functions() {
    let fault = format!(
        r#"
        local ints = {{-1, 0, 1, 2, 3, 4, 33, 256, 65535, 65537, 2^31 - 1, -2^31}}
        local floats = {{0, 0/0, 1/0, -1/0, 1e38, -5000, 300}}
        local texts = {{"", "ak47", "no such thing"}}
        local body, seed, round = bots.body, 0, 0
        local function pick(list)
            seed = (seed * 1103 + 12345) % 65536
            return list[seed % #list + 1]
        end
        local function argument(kind)
            if kind:find("char") then return pick(texts) or nil end
            if kind:find("bool") then return pick({{true, false}}) end
            return pick(kind:find("int") and ints or floats)
        end
        local called = 0
        local function call_round()
            round = round + 1
            for name, arguments in ([[{functions}]]):gmatch("%(%*([%w_]+)%)%(void %*cx([^)]*)%)") do
                local kinds = {{}}
                for kind in arguments:gmatch("[^,]+") do kinds[#kinds + 1] = kind end
                body.last_known_area, body.encounter_area = pick(ints), pick(ints)
                body.encounter_index, body.posture_count = pick(ints), pick(ints)
                body.pitch, body.yaw = pick(floats), pick(floats)
                local values = {{}}
                for i, kind in ipairs(kinds) do values[i] = argument(kind) end
                if round == 1 then
                    for i, kind in ipairs(kinds) do
                        if kind:find("char") then values[i] = nil end
                    end
                end
                bots.host[name](bots.cx, unpack(values, 1, #kinds))
                called = called + 1
            end
        end
        bots.think = function()
            if bots.me.time > 6.5 then
                for batch = 1, 10 do
                    if round == 60 then error("called " .. called) end
                    call_round()
                end
            end
        end
        "#,
        functions = super::host::Host::cdef()
    );
    let mut server = behind_a_crate_with(&format!("local bots = ... {fault}"));
    server.eng.prints.clear();
    server.run(13.0);
    let calls = format!("called {}", 60 * super::host::Host::NAMES.len());
    let last = server.eng.prints.last().expect("the error at the end");
    assert!(last.contains(&calls), "{last}");
    server.run(14.0);
}

#[test]
fn a_ladder_or_an_area_that_is_none_has_no_answer() {
    let server = behind_a_crate_with(
        "local bots = ...
        bots.think = function()
            local host, cx, ladder = bots.host, bots.cx, bots.ladder
            host.read_ladder(cx, 7)
            assert(ladder.entity == 0 and ladder.top_forward == 0)
            for _, id in ipairs({-1, 0, 99, 2^31 - 1}) do
                assert(not host.area_contains(cx, id))
                assert(host.compute_path(cx, id, false, 0, 0, 0, true) == 0)
                bots.body.last_known_area = id
                assert(host.closest_zone(cx, false) == -1)
                assert(host.compute_path(cx, 1, false, 0, 0, 0, true) == 0)
            end
            assert(host.find_path_point(cx, 300, -1, 0, 0, 0) == -1)
            error('all is well')
        end",
    );
    let error = &server.eng.prints.join("");
    assert!(error.contains("all is well"), "{error}");
}

/// A panic must not cross the frames of LuaJIT. It goes on behind them, and the next bot
/// still finds its mind.
#[test]
fn a_panic_under_a_mind_reaches_the_caller_of_the_game() {
    let mut server = behind_a_crate_with(
        "local bots = ...
        bots.think = function()
            bots.body.last_known_area = host.area_at(cx, 0, 0, 36)
            if bots.me.time > 6.5 then host.find_approach_points(cx) end
        end",
    );
    let nav = &mut server.game.state.bots.map.nav;
    let here = nav.area_at([300.0, 0.0, 36.0], 120.0).expect("the area");
    nav.delete_area(here);
    let run = |server: &mut Server| {
        let run = std::panic::AssertUnwindSafe(|| server.run(8.0));
        std::panic::catch_unwind(run)
    };
    let panic = run(&mut server).expect_err("a way from an area that is gone");
    let text = panic.downcast_ref::<String>().expect("a text");
    assert!(text.contains("a live navigation area"), "{text}");
    let Minds::Open(_) = server.game.state.bots.minds else {
        panic!("the minds are gone");
    };
}

#[test]
fn scripts_that_do_not_load_leave_the_bots_standing() {
    let mut server = scripted("this is no Lua");
    server.run(5.0);
    assert_eq!(presses(&mut server, !0), [0, 0]);
    assert!(server.bots().iter().all(|bot| server.lives(bot.0)));
}

/// A rogue does not guard who defuses, but it does defuse.
#[test]
fn a_hunting_ct_turns_to_the_planted_bomb_unless_a_rogue_would_only_guard() {
    let mut server = scripted(
        "local bots = ...
        bots.think = function()
            if bots.me.time < 6.2 then return end
            local said = {}
            for _, is_rogue in ipairs({false, true}) do
                local mind = {state_timestamp = bots.me.time}
                function mind:rogue() return is_rogue end
                function mind:can_see_loose_bomb() return false end
                function mind:idle() error('idle', 0) end
                function mind:should_investigate_noise() end
                function mind:update_look_around() error('hunt', 0) end
                local _, what = pcall(bots.states[bots.HUNT].update, mind)
                said[#said + 1] = what
            end
            error(bots.me.team .. ': ' .. table.concat(said, ' '), 0)
        end",
    );
    let wants = |server: &mut Server, defuser| {
        let state = &mut server.game.state;
        state.bots.minds = Minds::Unopened;
        state.bots.map.scenario = super::zones::Scenario::DefuseBomb;
        server.game.rules.bomb_planted = true;
        let (at, eng) = ([0.0; 3], &mut server.eng);
        let bomb =
            crate::bomb::shoot_satchel_charge(state, eng, 1, at, at, 45, None, &Default::default());
        let bomb = state.grenades.get_mut(&bomb.expect("an edict")).unwrap();
        bomb.c4.as_mut().expect("a bomb").defuser = defuser;
        // The manager's copies, which the bomb events set (OnEvent).
        server.game.state.bots.is_bomb_planted = true;
        server.game.state.bots.bomb_defuser = defuser;
        server.eng.prints.clear();
        server.run(server.eng.now + 0.5);
        server.game.state.grenades.clear();
        let said = server.eng.prints.join("");
        let ct = said.find("2: ").expect("a CT") + 3;
        said[ct..ct + 9].to_string()
    };
    server.run(6.0);
    assert_eq!(wants(&mut server, Some(2)), "idle hunt");
    assert_eq!(wants(&mut server, None), "idle idle");
}

#[test]
fn a_new_match_makes_the_bots_sure_again() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "2")]);
    server.run(6.0);
    server
        .game
        .players
        .get_mut(&1)
        .unwrap()
        .bot
        .as_mut()
        .unwrap()
        .morale = Morale::Terrible;
    server.eng.cvar_set_string(CvarRef::Name("sv_restart"), "1");
    server.run(9.0);
    let morale = server.game.players[&1].bot.as_ref().unwrap().morale;
    assert_eq!(morale, Morale::Positive);
}

#[test]
fn every_living_bot_but_the_one_that_acts_asks_itself_whether_it_is_a_rogue() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "3")]);
    server.run(6.0);
    let draws = |server: &mut Server, ent| {
        let before = server.eng.draws;
        server.game.state.bots.on_player_event(
            &Default::default(),
            &mut server.eng,
            ent,
            Deed::Silent {
                event: 0,
                other: None,
            },
        );
        server.eng.draws - before
    };
    // The longest a bot holds to its answer is 30 seconds.
    server.eng.set_time(100.0);
    assert_eq!(
        draws(&mut server, 1),
        4,
        "two bots, a time and a choice for each"
    );
    assert_eq!(draws(&mut server, 1), 0, "their answers still hold");
    assert_eq!(draws(&mut server, 8), 2, "the bot that acted before");
}

/// A `.nav` file of version 5 with one flat area around each team's spots of `Server`.
fn mesh(terrorist_place: &str, ct_place: &str) -> Vec<u8> {
    let mut file = Vec::new();
    for word in [gs_nav::NAV_MAGIC_NUMBER, gs_nav::NAV_VERSION, 0] {
        file.extend(word.to_le_bytes());
    }
    file.extend(2u16.to_le_bytes());
    for place in [terrorist_place, ct_place] {
        file.extend((place.len() as u16 + 1).to_le_bytes());
        file.extend(place.as_bytes());
        file.push(0);
    }
    file.extend(2u32.to_le_bytes());
    for (id, y) in [(1u32, 0.0f32), (2, 1000.0)] {
        file.extend(id.to_le_bytes());
        file.push(0);
        for side in [-400.0, y - 400.0, 0.0, 400.0, y + 400.0, 0.0, 0.0, 0.0] {
            file.extend(side.to_le_bytes());
        }
        // No connections, hiding spots, approach areas or encounter spots.
        file.extend([0; 4 * 4 + 1 + 1 + 4]);
        file.extend((id as u16).to_le_bytes());
    }
    file
}

/// The `Location` messages since the last call: the receiver and the body, in order.
fn locations(server: &mut Server) -> Vec<(u16, String)> {
    let id = server.game.ids.get(Msg::Location);
    let sent = std::mem::take(&mut server.eng.sent).into_iter();
    let located = sent.filter(|(_, kind, _)| *kind == id);
    let one = located.map(|(dest, _, body)| match dest {
        MsgDest::One(ent) => (ent, format!("{} {}", body[0], text(&body[1..]))),
        other => panic!("a Location to {other:?}"),
    });
    one.collect()
}

/// A message string up to its NUL, which ends the message.
fn text(body: &[u8]) -> &str {
    let (end, text) = body.split_last().expect("a string");
    assert_eq!(*end, 0);
    std::str::from_utf8(text).expect("plain text")
}

fn located(expected: &[(u16, &str)]) -> Vec<(u16, String)> {
    let owned = expected.iter().map(|&(ent, text)| (ent, text.to_string()));
    owned.collect()
}

/// CBasePlayer::UpdateLocation.
#[test]
fn where_bots_may_play_a_team_hears_in_which_place_its_players_are() {
    const CHATTER: &[u8] = b"
        BaseDir radio/
        Place TSpawn Radio EVENT_RADIO_COVER_ME t.wav End
        Place ASpotWithANameThatIsLongerThanTheField ct.wav End";
    let long = "ASpotWithANameThatIsLongerThanTheField";
    let files: [(&str, &[u8]); 2] = [
        ("maps/test.nav", &mesh("tspawn", long)),
        ("BotChatter.db", CHATTER),
    ];
    let mut server = Server::start_with(None, &[("mp_autoteambalance", "0")], &files);
    server.game.ids = crate::player::usermsg::link(&mut server.eng);

    // The Spawn of ClientPutInServer, at the first Terrorist spot and in no team yet.
    server.human(1, "1");
    let first = locations(&mut server);
    assert_eq!(first, located(&[(1, "1 #TSpawn"), (1, "1 #TSpawn")]));
    server.human(2, "2");
    let second = locations(&mut server);
    let cut = format!("2 #{}", &long[..30]);
    let newcomer = [(1, "2 "), (2, "2 #TSpawn")];
    assert_eq!(second[..2], located(&newcomer));
    assert_eq!(second[2..4], located(&[(1, "2 "), (2, &cut)]));

    // A cut name never equals the place, so it goes out again every two seconds.
    let mut heard = Vec::new();
    let start = server.eng.now;
    for step in 1..=50 {
        server.eng.set_time(start + step as f32 * 0.1);
        for ent in [1, 2] {
            server.game.player_pre_think(&mut server.eng, ent);
        }
        heard.extend(locations(&mut server));
    }
    assert_eq!(heard, located(&[(2, &cut), (2, &cut)]));

    // Player 1 walks over to the CTs. The other team hears nothing of it.
    server.eng.ent_mut(1).unwrap().origin = [0.0, 1000.0, 1.0];
    server.game.player_pre_think(&mut server.eng, 1);
    let walked = format!("1 #{}", &long[..30]);
    assert_eq!(locations(&mut server), located(&[(1, &walked)]));

    // The teams are swapped one player at a time, so both are CTs when player 1, back at its
    // spot, has changed.
    server.eng.ent_mut(1).unwrap().origin = [0.0, 0.0, 1.0];
    assert!(server.command(&["swapteams", "0"]));
    let swapped = [(1, "1 #TSpawn"), (2, "1 #TSpawn"), (1, "2 "), (2, &cut)];
    assert_eq!(locations(&mut server), located(&swapped));
}

/// The names without a BotChatter.db, and none without bots.
#[test]
fn a_place_has_its_default_name_without_the_phrases_and_none_without_bots() {
    for (bots, expected) in [
        (true, &[(1, "1 #TSpawn"), (1, "1 #TSpawn")][..]),
        (false, &[]),
    ] {
        let mesh = mesh("TSpawn", "CTSpawn");
        let mut server = Server::start_with(None, &[], &[("maps/test.nav", &mesh)]);
        server.game.ids = crate::player::usermsg::link(&mut server.eng);
        if !bots {
            server.game.state.bots.cvars = None;
        }
        server.human(1, "1");
        assert_eq!(locations(&mut server), located(expected), "bots: {bots}");
    }
}

/// A server with one bot at 0 0 0, and a crate `WALL` between it and the only place from where
/// somebody can come to its area.
fn behind_a_crate() -> Server {
    behind_a_crate_with("")
}

/// The same with scripts that get `lua` added.
fn behind_a_crate_with(lua: &str) -> Server {
    let mut server = scripted(lua);
    server.eng.cvar_set_string(CvarRef::Name("bot_quota"), "1");
    server.run(6.0);
    let keys = [("material", "1"), ("health", "10")].map(|(k, v)| (k.to_string(), v.to_string()));
    let game = &mut server.game;
    crate::breakable::func_breakable_spawn(&mut game.state, &mut server.eng, WALL, &keys);
    let v = server.eng.ent_mut(WALL).unwrap();
    v.classname = "func_breakable".to_string();
    v.model = "*1".to_string();
    let size = ([100.0, -500.0, -100.0], [150.0, 500.0, 100.0]);
    (v.absmin, v.absmax) = size;
    server.eng.walls.push(size);

    let mesh = &mut game.state.bots.map.nav;
    let mut area = |x: f32| mesh.new_flat_area([x - 50.0, -50.0, 0.0], [x + 50.0, 50.0, 0.0]);
    let [mut near, here, prev] = [0.0, 300.0, 400.0].map(&mut area);
    let [here, prev] = [here, prev].map(|area| Some(mesh.add_area(area)));
    near.approach.push(gs_nav::ApproachInfo {
        here,
        prev,
        prev_to_here: gs_nav::NavDir::West as u8,
        ..Default::default()
    });
    mesh.add_area(near);
    server
}

const WALL: u16 = 40;

#[test]
fn a_bot_remembers_the_approaches_as_they_were_when_it_came() {
    let points = |changes: fn(&mut Server)| {
        let mut server = behind_a_crate();
        let area = server
            .game
            .state
            .bots
            .map
            .nav
            .area_at([0.0, 0.0, 36.0], 120.0);
        find_approach_points(&mut server.world(), 1, [0.0, 0.0, 36.0], area);
        changes(&mut server);
        approach_points(&mut server.world(), 1).to_vec()
    };
    let behind_the_crate = points(|_| ());
    assert_ne!(
        behind_the_crate,
        [[350.0, 0.0, 0.0]],
        "the crate is in the way"
    );
    let broken = points(|server| {
        let World {
            state,
            mut actors,
            eng,
        } = server.world();
        crate::breakable::breakable_use(state, &mut actors, eng, WALL);
        server.eng.walls.clear();
    });
    assert_eq!(broken, behind_the_crate);
    assert_eq!(
        points(|server| server.eng.walls.clear()),
        [[350.0, 0.0, 0.0]]
    );
}

/// CCSBot::TakeDamage: a hit from a living enemy is remembered and ends the feeling of safety; a
/// human teammate's hit draws the time of the "FriendlyFire" line.
#[test]
fn a_bot_hit_by_an_enemy_notes_when_and_no_longer_feels_safe() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "2")]);
    server.run(6.0);
    assert_ne!(server.game.players[&1].team, server.game.players[&2].team);
    server
        .game
        .players
        .get_mut(&1)
        .unwrap()
        .bot
        .as_mut()
        .unwrap()
        .safe_time = 30.0;
    super::body::hurt(
        &Default::default(),
        &mut server.game.state.bots,
        &mut server.eng,
        &mut server.game.players,
        (1, 2),
        10.0,
    );
    let bot = server.game.players[&1].bot.as_ref().unwrap();
    assert_eq!(bot.body.attacked_timestamp, server.eng.now);
    assert_eq!(bot.safe_time, 8.0);

    // The round time is compared before it is rounded to a float: here it is a hair later than the
    // safe time, which stays.
    server
        .game
        .players
        .get_mut(&1)
        .unwrap()
        .bot
        .as_mut()
        .unwrap()
        .safe_time = 20.0;
    let round_time = 20.0 + f64::EPSILON * 64.0;
    super::body::hurt(
        &Default::default(),
        &mut server.game.state.bots,
        &mut server.eng,
        &mut server.game.players,
        (1, 2),
        round_time,
    );
    let bot = server.game.players[&1].bot.as_ref().unwrap();
    assert_eq!(bot.safe_time, 20.0);

    let team = match server.game.players[&1].team {
        Some(Team::Terrorist) => "1",
        _ => "2",
    };
    server.human(3, team);
    server
        .game
        .players
        .get_mut(&1)
        .unwrap()
        .bot
        .as_mut()
        .unwrap()
        .body
        .attacked_timestamp = 0.0;
    let before = server.eng.draws;
    super::body::hurt(
        &Default::default(),
        &mut server.game.state.bots,
        &mut server.eng,
        &mut server.game.players,
        (1, 3),
        10.0,
    );
    assert_eq!(server.eng.draws - before, 1, "the FriendlyFire delay");
    let bot = server.game.players[&1].bot.as_ref().unwrap();
    assert_eq!(bot.body.attacked_timestamp, 0.0, "a friend is no attacker");
}

/// CCSBotManager::GetPlayerPriority: escorting hostages counts only where the scenario is to rescue
/// them.
#[test]
fn only_in_a_hostage_map_does_an_escorting_ct_bot_come_first() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "2")]);
    server.run(6.0);
    let (&ent, _) = server
        .game
        .players
        .iter()
        .find(|(_, p)| p.team == Some(Team::CounterTerrorist))
        .expect("a CT bot");
    let player = server.game.players.get_mut(&ent).unwrap();
    let bot = player.bot.as_mut().unwrap();
    bot.body.escort_count = 1;
    let id = bot.id;
    let priority = |server: &mut Server, scenario| {
        server.game.state.bots.map.scenario = scenario;
        let player = &server.game.players[&ent];
        server.game.state.bots.player_priority(&server.eng, player)
    };
    use super::zones::Scenario;
    assert_eq!(priority(&mut server, Scenario::RescueHostages), 1);
    assert_eq!(priority(&mut server, Scenario::Deathmatch), 1 + id);
}

/// What the bot in slot 1 sees in one look around, when `change` changed what it senses.
fn look(server: &mut Server, change: impl Fn(&mut super::senses::Senses)) -> (Option<u16>, Body) {
    let mut world = server.world();
    // SAFETY: zero is a value of each field of both.
    let (mut senses, mut body): (super::senses::Senses, Body) = unsafe { std::mem::zeroed() };
    senses.fill(&world, 1, true).expect("a bot");
    change(&mut senses);
    let threat = super::sight::look(&mut world, (1, &senses), &mut body);
    (threat, body)
}

/// UpdateReactionQueue: a zombie looks for nobody, so it sees no human friend either.
#[test]
fn a_zombie_bot_sees_no_human_friend() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "1")]);
    server.run(6.0);
    let team = match server.game.players[&1].team {
        Some(Team::Terrorist) => "1",
        _ => "2",
    };
    server.human(2, team);
    server.run(7.0);
    let friend = |server: &mut Server, zombie| {
        let (_, body) = look(server, |senses| senses.bot_zombie = zombie);
        body.human_friend
    };
    assert_eq!(friend(&mut server, 0.0), 2);
    assert_eq!(friend(&mut server, 1.0), 0);
}

/// In free for all no death is a friend's.
#[test]
fn in_free_for_all_no_death_is_a_friends() {
    use super::events::{death_news, DIED_BY_BOT, DIED_BY_FRIEND, DIED_FRIEND};
    let mut server = Server::start_with(
        Some(&eight()),
        &[("bot_quota", "3")],
        &[("maps/test.nav", &mesh("", ""))],
    );
    server.run(6.0);
    let team = server.game.players[&1].team;
    let (&friend, _) = server
        .game
        .players
        .iter()
        .find(|(&e, p)| e != 1 && p.team == team)
        .expect("a teammate");
    let news = |server: &mut Server| {
        let world = server.world();
        death_news(&world.actors, &*world.eng, team, friend, Some(1))
    };
    let bits = DIED_FRIEND | DIED_BY_FRIEND | DIED_BY_BOT;
    assert_eq!(news(&mut server), i32::from(friend) | 1 << 8 | bits);
    server
        .eng
        .cvar_set_string(CvarRef::Name("mp_freeforall"), "1");
    assert_eq!(news(&mut server), i32::from(friend) | 1 << 8 | DIED_BY_BOT);
}

/// IsBusy, counts IsSniping, which is also on the way to the spot. CCSBot::Attack: a bot at a
/// hiding spot holds its position in 60 of 100 fights, also when it would not see its enemy from
/// there.
#[test]
fn a_bot_on_its_way_to_snipe_is_busy_and_one_at_a_hiding_spot_likes_to_stay() {
    let mut server = scripted(
        "bots.think = function()
            if me.slot ~= 1 or me.time < 6.2 then return end
            local mind, said = wake(), {}
            mind.task = bots.TASK_MOVE_TO_SNIPER_SPOT
            said[1] = tostring(mind:is_busy())
            host.sees_when_crouched = function() return false end
            for _, hides in ipairs({false, true}) do
                function mind:is_at_hiding_spot() return hides end
                local holds = 0
                for _ = 1, 100 do
                    mind:attack(2)
                    if mind.crouch_and_hold then holds = holds + 1 end
                    mind:stop_attacking()
                end
                said[#said + 1] = tostring(holds > 40 and holds < 80) .. ' ' .. tostring(holds > 0)
            end
            error('said: ' .. table.concat(said, ' '), 0)
        end",
    );
    server.run(6.5);
    let said = server.eng.prints.join("");
    assert!(said.contains("said: true false false true true"), "{said}");
}

/// A server with two enemy bots on the mesh, where the one in slot 1 looks at the other, which
/// runs. Nobody overlooks a runner.
fn face_to_face(cvars: &[(&str, &str)]) -> Server {
    let nav = mesh("", "");
    let files: &[(&str, &[u8])] = &[("maps/test.nav", &nav)];
    let mut server = Server::start_with(Some(&eight()), cvars, files);
    server.run(6.0);
    assert_ne!(server.game.players[&1].team, server.game.players[&2].team);
    let ahead = if server.eng.ent(1).unwrap().origin[1] < 500.0 {
        90.0
    } else {
        -90.0
    };
    server.eng.ent_mut(1).unwrap().angles = [0.0, ahead, 0.0];
    server.eng.ent_mut(2).unwrap().velocity = [250.0, 0.0, 0.0];
    server
}

fn set_reaction_time(server: &mut Server, seconds: f32) {
    let bot = server.game.players.get_mut(&1).unwrap().bot.as_mut();
    let bot = bot.expect("a bot");
    let mut profile = (*bot.profile).clone();
    profile.reaction_time = seconds;
    bot.profile = profile.into();
}

/// The reaction queue: a bot that needs half a second is conscious of the enemy five looks after
/// the one that found it.
#[test]
fn a_bot_notices_an_enemy_once_its_reaction_time_is_over() {
    let mut server = face_to_face(&[("bot_quota", "2")]);
    set_reaction_time(&mut server, 0.5);
    let bot = server.game.players.get_mut(&1).unwrap().bot.as_mut();
    bot.expect("a bot").vision.clear();
    let seen: Vec<_> = (0..7).map(|_| look(&mut server, |_| ()).0).collect();
    let (before, after) = seen.split_at(5);
    assert_eq!(before, [None; 5]);
    assert_eq!(after, [Some(2); 2]);
}

/// CBotManager::IsLineBlockedBySmoke: no bot sees through the cloud, which stays for four seconds
/// after its grenade.
#[test]
fn smoke_hides_an_enemy_until_the_cloud_is_gone() {
    let mut server = face_to_face(&[("bot_quota", "2")]);
    set_reaction_time(&mut server, 0.0);
    let sees = |server: &mut Server| look(server, |_| ()).0 == Some(2);
    assert!(sees(&mut server));
    let [me, enemy] = [1, 2].map(|ent| server.eng.ent(ent).unwrap().origin);
    let between = [0, 1, 2].map(|i| (me[i] + enemy[i]) / 2.0);
    const GRENADE: u16 = 50;
    server.game.state.bots.smokes.add(GRENADE, between);
    assert!(!sees(&mut server));
    let now = server.eng.now;
    server.game.state.bots.smokes.remove(now, GRENADE);
    server.eng.set_time(now + 3.9);
    assert!(!sees(&mut server));
    server.eng.set_time(now + 4.1);
    assert!(sees(&mut server));
}

/// CBotManager::IsLineBlockedBySmoke: a bot sees through 0.7 times 115 units of smoke, which is
/// 80.5 as a float, and through no more. The way through the cloud is not rounded before its
/// length.
#[test]
fn a_bot_sees_through_eighty_and_a_half_units_of_smoke() {
    let blocks = |at, from, to| {
        let mut smokes = super::sight::Smokes::default();
        smokes.add(50, at);
        smokes.block(0.0, from, to)
    };
    assert!(!blocks([40.0, 0.0, 0.0], [0.0; 3], [80.5, 0.0, 0.0]));
    assert!(blocks([40.0, 0.0, 0.0], [0.0; 3], [80.51, 0.0, 0.0]));
    // 80.50007 units of smoke, and 80.49992 if each step is rounded
    let at = [-148.526_58, 462.010_65, 0.0];
    assert!(blocks(at, [-889.0, -115.0, 0.0], [704.0, 855.0, 0.0]));
}

/// CCSBot::FindGrenadeTossPathTarget: the height of a place on the path is rounded once, with the
/// 36 units already added.
#[test]
fn the_height_of_a_grenade_toss_target_is_rounded_once() {
    use super::senses::{Paths, Senses};
    // SAFETY: zero is a value of each field.
    let (senses, mut paths): (Senses, Paths) = unsafe { std::mem::zeroed() };
    (paths.z[0], paths.x[1], paths.z[1]) = (48.0, 112.0, 130.0);
    let mut eng = Double::new(8);
    let spot =
        super::path::grenade_toss_target(&Default::default(), &mut eng, (0, &senses), &paths, 0, 1);
    // 167.842_35 if each step is rounded
    assert_eq!(spot.map(|spot| spot[2]), Some(167.842_36));
}

/// CCSBot::Update: a bot that becomes conscious of an enemy has it as its enemy, and counts it
/// among those that are near.
#[test]
fn a_bot_takes_the_player_it_notices_as_its_enemy() {
    let mut server = face_to_face(&[("bot_quota", "2")]);
    set_reaction_time(&mut server, 0.0);
    let enemy_of = |server: &Server| {
        let bot = server.game.players[&1].bot.as_ref().expect("a bot");
        (bot.body.enemy, bot.body.nearby_enemies)
    };
    assert_eq!(enemy_of(&server).0, 0);
    let end = server.eng.now + 0.5;
    server.run(end);
    assert_eq!(enemy_of(&server), (2, 1));
}

/// CCSBot::OnEvent: a step reaches 1100 units, a shot further, and a lesser noise does not take the
/// place of a recent one.
#[test]
fn a_bot_hears_what_is_near_and_keeps_the_noise_that_matters_more() {
    use super::events::Priority;
    let mut server = face_to_face(&[("bot_quota", "2")]);
    let heard = |server: &mut Server, deed, time: f32, y: f32| {
        server.eng.set_time(time);
        let me = server.eng.ent(1).unwrap().origin;
        let aside = if me[1] < 500.0 { y } else { -y };
        server.eng.ent_mut(2).unwrap().origin = [me[0], me[1] + aside, me[2]];
        let bots = &mut server.game.state.bots;
        for (&ent, player) in &server.game.players {
            bots.meet(ent, player, None);
        }
        bots.on_player_event(&Default::default(), &mut server.eng, 2, deed);
        let noise = &bots.listeners[&1].noise;
        (noise.timestamp, noise.priority)
    };
    let none = heard(&mut server, Deed::Stepped, 20.0, 1101.0);
    assert!(none.0 < 20.0, "too far for a step");
    let step = heard(&mut server, Deed::Stepped, 20.0, 1099.0);
    assert_eq!(step, (20.0, Priority::Low));
    let shot = heard(&mut server, Deed::HeExploded, 21.0, 900.0);
    assert_eq!(shot, (21.0, Priority::High));
    let closer_step = heard(&mut server, Deed::Stepped, 22.0, 500.0);
    assert_eq!(closer_step, shot, "the bang is recent");
    let late_step = heard(&mut server, Deed::Stepped, 24.5, 500.0);
    assert_eq!(late_step, (24.5, Priority::Low), "the bang has faded");
}

/// CCSBot::OnEvent: two distances that are one float are no tie. The old one is a root that is not
/// rounded, so here the new noise is closer. The places are from a match on as_oilrig, moved up to
/// the mesh.
#[test]
fn a_noise_as_far_as_the_last_one_counts_if_its_rounded_distance_is_less() {
    use super::events::Priority;
    let mut server = face_to_face(&[("bot_quota", "2")]);
    server.eng.set_time(20.0);
    server.eng.ent_mut(1).unwrap().origin = [607.1636, -456.45407, 836.0];
    server.eng.ent_mut(2).unwrap().origin = [144.4619, -385.93353, 0.0];
    let bots = &mut server.game.state.bots;
    for (&ent, player) in &server.game.players {
        bots.meet(ent, player, None);
    }
    let noise = &mut bots.listeners.get_mut(&1).unwrap().noise;
    noise.pos = [268.11386, -250.0, -36.0];
    (noise.timestamp, noise.priority) = (19.0, Priority::Low);
    bots.on_player_event(&Default::default(), &mut server.eng, 2, Deed::Stepped);
    assert_eq!(bots.listeners[&1].noise.timestamp, 20.0);
}

/// InvestigateNoiseState: a bot that hears a bang nearby goes to see what it was.
#[test]
fn a_bot_goes_to_where_it_heard_an_enemy() {
    let mut server = face_to_face(&[("bot_quota", "2"), ("bot_debug", "4")]);
    // Nobody sees anybody through it.
    let wall = ([-9999.0, 450.0, -9999.0], [9999.0, 550.0, 9999.0]);
    server.eng.walls.push(wall);
    server.run(40.0);
    server.eng.prints.clear();
    for _ in 0..10 {
        for (&ent, player) in &server.game.players {
            server.game.state.bots.meet(ent, player, None);
        }
        let bots = &mut server.game.state.bots;
        bots.on_player_event(&Default::default(), &mut server.eng, 2, Deed::HeExploded);
        let end = server.eng.now + 1.0;
        server.run(end);
    }
    let said = server.eng.prints.join("");
    assert!(said.contains("-> InvestigateNoise"), "{said}");
}

/// FireWeaponAtEnemy, in the Attack state: a bot shoots the enemy that it notices.
#[test]
fn a_bot_shoots_the_enemy_it_notices() {
    let mut server = face_to_face(&[("bot_quota", "2")]);
    set_reaction_time(&mut server, 0.0);
    assert_ne!((0..5).map(|_| presses(&mut server, 1)[0]).sum::<usize>(), 0);
}

/// CCSBot::Upkeep: the chest is a quarter of exactly 36 units below the origin of the enemy, also
/// where the height of the bot's own feet has no exact float.
#[test]
fn the_aim_at_the_chest_does_not_depend_on_the_rounding_of_the_feet() {
    let mut server = scripted(
        "local think, done = bots.think, false
        bots.think = function(full)
            think(full)
            if me.slot == 1 and me.z < -400 and not done then
                done = true
                local mind = wake()
                body.enemy, body.crouching = 2, false
                mind.is_enemy_visible, mind.visible_enemy_parts = true, 1
                mind.aim_offset_timestamp = 99
                mind.aim_offset_z, mind.aim_goal_z = 0, 0
                mind:aim()
                host.position_of(cx, 2)
                host.print(cx, string.format('%.9g below', answer.z - mind.aim_z))
            end
        end",
    );
    server.eng.cvar_set_string(CvarRef::Name("bot_debug"), "4");
    server.run(6.5);
    let bot = server.game.players.get_mut(&1).unwrap().bot.as_mut();
    let bot = bot.unwrap();
    let mut profile = (*bot.profile).clone();
    profile.skill = 0.5;
    bot.profile = profile.into();
    server.eng.ent_mut(1).unwrap().origin[2] = -482.964_02;
    server.run(7.0);
    let said = server.eng.prints.join("");
    assert!(said.contains(" 9 below"), "{said}");
}

/// CCSBot::UpdatePathMovement: the point that a bot looks at is interpolated without rounding, and
/// a hair decides between two whole degrees.
#[test]
fn the_look_along_the_path_is_not_rounded_on_the_way() {
    let mut server = scripted(
        "bots.think = function()
            if me.slot ~= 1 or me.x > -1400 then return end
            local paths = ffi.cast('const Paths *', bots.paths)
            local x, y = ffi.cast('float *', paths.x), ffi.cast('float *', paths.y)
            local z = ffi.cast('float *', paths.z)
            local nodes = {
                { -1500, 95, -191.96875 },
                { -1500, 45, -207.96875 },
                { -1487.5, 20, -223.96875 },
                { -1487.5, -30, -223.96875 },
                { -1487.5, -155, -223.96875 },
                { -1170, -287.5, -223.968735 },
                { -670, -287.5, -223.96875 },
            }
            for i, node in ipairs(nodes) do
                local at = me.slot * 256 + i - 1
                x[at], y[at], z[at] = node[1], node[2], node[3]
            end
            local mind = wake()
            mind.path_index, mind.path_length = 2, #nodes
            mind.goal_x, mind.goal_y, mind.goal_z = -1487.5, 20, -223.96875
            mind:follow_path(false)
            error('looks at ' .. mind.look_ahead_angle, 0)
        end",
    );
    server.run(6.5);
    let origin = [-1500.558, 46.508_49, -157.661_55];
    server.eng.ent_mut(1).unwrap().origin = origin;
    server.run(6.7);
    let said = server.eng.prints.join("");
    assert!(said.contains("looks at 304"), "{said}");
}

/// CCSBot::Attack: a zombie and a bot that mimics a player never attack.
#[test]
fn a_zombie_or_a_mimic_never_attacks() {
    let attacks = |cvar| {
        let mut server = scripted(
            "bots.think = function()
                if me.slot ~= 1 or me.time < 6.2 then return end
                wake():attack(2)
                error('attacks: ' .. tostring(body.is_attacking), 0)
            end",
        );
        server.eng.cvar_set_string(CvarRef::Name(cvar), "1");
        server.run(6.5);
        let said = server.eng.prints.join("");
        assert!(said.contains("attacks: "), "{said}");
        said.contains("attacks: true")
    };
    assert!(attacks("bot_chatter"));
    assert!(!attacks("bot_zombie"));
    assert!(!attacks("bot_mimic"));
}

/// CCSBot::IsFriendInLineOfFire: a living teammate that the bullet would hit, and nobody in free
/// for all.
#[test]
fn a_friend_in_the_line_of_fire_is_a_living_teammate() {
    let mut server = scripted(
        "bots.think = function()
            if me.slot ~= 1 or me.time < 6.2 then return end
            error('friend: ' .. tostring(host.is_friend_in_line_of_fire(cx)), 0)
        end",
    );
    server.eng.cvar_set_string(CvarRef::Name("bot_quota"), "3");
    server.run(6.0);
    let team = |ent: u16| server.game.players[&ent].team;
    let (friend, enemy) = if team(1) == team(2) { (2, 3) } else { (3, 2) };
    assert!(team(1) == team(friend) && team(1) != team(enemy));
    let is_friend = |server: &mut Server, hit| {
        server.eng.trace_blocks = vec![crate::double::TraceBlock {
            hit,
            fraction: 0.5,
            ..Default::default()
        }];
        // A mind that failed runs again as a new one.
        server.game.state.bots.minds = Minds::default();
        server.eng.prints.clear();
        let end = server.eng.now.max(6.2) + 0.2;
        server.run(end);
        let said = server.eng.prints.join("");
        assert!(said.contains("friend: "), "{said}");
        said.contains("friend: true")
    };
    assert!(is_friend(&mut server, friend));
    assert!(!is_friend(&mut server, enemy));
    let free_for_all = CvarRef::Name("mp_freeforall");
    server.eng.cvar_set_string(free_for_all, "1");
    assert!(!is_friend(&mut server, friend), "free for all");
    server.eng.cvar_set_string(free_for_all, "0");
    server.eng.ent_mut(friend).unwrap().deadflag = crate::consts::DEAD_DEAD as _;
    assert!(!is_friend(&mut server, friend), "dead");
}

/// The end of the line in CCSBot::IsFriendInLineOfFire, at a yaw of 30.
#[test]
fn the_line_of_fire_ends_where_the_sum_is_rounded_once() {
    let mut server = scripted(
        "bots.think = function()
            if me.slot ~= 1 or me.time < 6.2 then return end
            body.pitch, body.yaw, body.roll = 0, 30, 0
            error('friend: ' .. tostring(host.is_friend_in_line_of_fire(cx)), 0)
        end",
    );
    server.eng.cvar_set_string(CvarRef::Name("bot_quota"), "3");
    server.run(6.0);
    let team = |ent: u16| server.game.players[&ent].team;
    let friend = if team(1) == team(2) { 2 } else { 3 };
    let bot = server.eng.ent_mut(1).unwrap();
    (bot.origin, bot.view_ofs) = ([243.188, 665.7, 0.0], [0.0; 3]);
    bot.punchangle = [0.0; 3];
    server.eng.trace_blocks = vec![crate::double::TraceBlock {
        end: Some([8_903.441, 5_665.7, 0.0]),
        hit: friend,
        fraction: 0.5,
        ..Default::default()
    }];
    server.run(6.4);
    let said = server.eng.prints.join("");
    assert!(said.contains("friend: true"), "{said}");
}

/// The shield in AttackState::OnUpdate: it goes up before an enemy that looks at the bot and down
/// before one that reloads, and from time to time the bot changes its mind.
#[test]
fn a_bot_raises_its_shield_before_an_enemy_that_could_shoot() {
    let toggles = |is_drawn: bool, enemy_reloads: bool, is_undecided: bool| {
        let mut server = scripted(&format!(
            "bots.think = function()
                if me.slot ~= 1 or me.time < 6.2 then return end
                local mind = wake()
                host.is_looking_at_me = function() return true end
                mind:attack(2)
                mind.is_enemy_visible, mind.reacquire_timestamp = true, 99
                body.is_threat_reloading = {enemy_reloads}
                if {is_undecided} then mind.shield_toggle_timestamp = 0 end
                local said = {{}}
                for time = 1, 2 do
                    body.buttons = 0
                    mind:update_attack()
                    said[time] = tostring(body.buttons ~= 0)
                end
                error('shield: ' .. table.concat(said, ' '), 0)
            end"
        ));
        server.run(6.0);
        let player = server.game.players.get_mut(&1).unwrap();
        (player.owns_shield, player.shield_drawn) = (true, is_drawn);
        server.run(6.5);
        let said = server.eng.prints.join("");
        let at = said.find("shield: ").unwrap_or_else(|| panic!("{said}"));
        said[at + 8..].lines().next().unwrap().to_string()
    };
    assert_eq!(toggles(false, false, false), "true true", "up");
    assert_eq!(toggles(true, false, false), "false false", "it stays up");
    assert_eq!(toggles(false, true, false), "false false", "it stays down");
    assert_eq!(toggles(true, true, false), "true true", "down");
    assert_eq!(toggles(true, false, true), "false true", "it had enough");
}

/// CCSBot::GetAttacker: an enemy that left the server is no attacker, whoever takes its slot.
#[test]
fn a_bot_forgets_the_attacker_that_left() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "2")]);
    server.run(6.0);
    super::body::hurt(
        &Default::default(),
        &mut server.game.state.bots,
        &mut server.eng,
        &mut server.game.players,
        (1, 2),
        10.0,
    );
    let attacker = |server: &Server| server.game.players[&1].bot.as_ref().unwrap().body.attacker;
    assert_eq!(attacker(&server), 2);
    server.game.client_disconnect(&mut server.eng, 2);
    assert_eq!(attacker(&server), 0);
}

/// CCSBot::OnTouchingWeapon: a bot drops its rifle for one on the ground that it likes more, unless
/// it saw an enemy just now.
#[test]
fn a_bot_takes_the_better_rifle_on_the_ground_once_the_fight_is_over() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "2")]);
    server.run(6.0);
    server.give(1, "weapon_ak47");
    let liked = server.primary(1);
    assert!(server
        .game
        .client_command(&mut server.eng, 1, "drop weapon_ak47"));
    let (&on_ground, _) = server.game.state.weaponboxes.iter().next().unwrap();
    server.eng.ent_mut(on_ground).unwrap().flags |= crate::player::FL_ONGROUND;
    server.give(1, "weapon_m3");
    let old = server.primary(1);
    let now = server.eng.now;
    let mut touch = |seconds_ago: f32, preference: &str| {
        let bot = server.game.players.get_mut(&1).unwrap().bot.as_mut();
        let bot = bot.unwrap();
        let mut profile = (*bot.profile).clone();
        let liked = preference
            .split(' ')
            .map(crate::weapons::alias::alias_to_weapon_id);
        profile.weapon_preference = liked.collect();
        bot.profile = profile.into();
        bot.body.last_saw_enemy = now - seconds_ago;
        server.game.touch(&mut server.eng, on_ground, 1);
        server.game.players[&1].items[1]
    };
    assert_eq!(touch(2.0, "ak47 m3"), Some(old), "it saw an enemy");
    assert_eq!(
        touch(3.0, "awp m3 ak47"),
        Some(old),
        "it likes its own more"
    );
    assert_eq!(touch(3.0, "awp ak47 m3"), Some(liked));
}

/// OnTouchingWeapon stopped by a listener: the bot keeps the rifle it has.
#[test]
fn k1_a_stopped_on_touching_weapon_keeps_the_bots_rifle() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "2")]);
    server.run(6.0);
    server.give(1, "weapon_ak47");
    assert!(server
        .game
        .client_command(&mut server.eng, 1, "drop weapon_ak47"));
    let (&on_ground, _) = server.game.state.weaponboxes.iter().next().unwrap();
    server.eng.ent_mut(on_ground).unwrap().flags |= crate::player::FL_ONGROUND;
    server.give(1, "weapon_m3");
    let old = server.primary(1);
    let now = server.eng.now;
    let bot = server
        .game
        .players
        .get_mut(&1)
        .unwrap()
        .bot
        .as_mut()
        .unwrap();
    let mut profile = (*bot.profile).clone();
    profile.weapon_preference = ["awp", "ak47", "m3"]
        .iter()
        .map(|w| crate::weapons::alias::alias_to_weapon_id(w))
        .collect();
    bot.profile = profile.into();
    bot.body.last_saw_enemy = now - 3.0;
    server
        .game
        .combat_hooks_mut()
        .on_touching_weapon
        .on_pre(gs_hooks::PRIORITY_DEFAULT, |_, _, _| {
            gs_hooks::Status::Supercede(())
        });
    server.game.touch(&mut server.eng, on_ground, 1);
    assert_eq!(server.game.players[&1].items[1], Some(old));
}

/// The bot in slot 1 takes a hit of the one in slot 2. Returns how often it panicked.
fn hit(server: &mut Server) -> usize {
    hit_by(server, 2)
}

fn hit_by(server: &mut Server, attacker: u16) -> usize {
    server.eng.prints.clear();
    let World {
        state,
        mut actors,
        eng,
    } = server.world();
    let bits = crate::consts::DMG_BULLET;
    let (victim, by) = (1, attacker);
    crate::combat::damage::player_take_damage(state, &mut actors, eng, victim, by, by, 1.0, bits);
    let cries = server.eng.prints.iter();
    cries.filter(|text| text.contains("Aaaah!")).count()
}

/// CCSBot::TakeDamage: a bot panics when an enemy that it does not see hurts it, unless it is still
/// surprised.
#[test]
fn a_bot_panics_when_an_enemy_it_does_not_see_hurts_it() {
    let mut server = face_to_face(&[("bot_quota", "2"), ("bot_debug", "4")]);
    let ahead = server.eng.ent(1).unwrap().angles;
    let look_to = |server: &mut Server, yaw| {
        server.eng.ent_mut(1).unwrap().angles = [0.0, yaw, 0.0];
    };
    let now = server.eng.now;
    look_to(&mut server, ahead[1]);
    assert_eq!(hit(&mut server), 0, "it sees who shoots");
    server.eng.set_time(now + 0.1);
    look_to(&mut server, ahead[1] + 180.0);
    assert_eq!(hit(&mut server), 1);
    server.eng.set_time(now + 5.0);
    assert_eq!(hit(&mut server), 0, "it is still surprised");
    server.eng.set_time(now + 5.2);
    assert_eq!(hit(&mut server), 1);
}

/// CCSBot::IsVisible: in free for all a bot that falls is its own enemy. Straight below or above a
/// player the edges are along y, so it sees itself when it looks there.
#[test]
fn a_bot_that_hurts_itself_panics_only_when_it_looks_along_x() {
    let mut server = face_to_face(&[
        ("bot_quota", "2"),
        ("bot_debug", "4"),
        ("mp_freeforall", "1"),
    ]);
    let now = server.eng.now;
    for (n, (yaw, panics)) in [(90.0, 0), (0.0, 1), (-90.0, 0), (180.0, 1)]
        .into_iter()
        .enumerate()
    {
        server.eng.set_time(now + 6.0 * n as f32 + 0.1);
        server.eng.ent_mut(1).unwrap().angles = [0.0, yaw, 0.0];
        assert_eq!(hit_by(&mut server, 1), panics, "yaw {yaw}");
    }
}

/// CCSBot::Panic: the published build rounds `dir.x * size` before the sum, but not for an enemy
/// ahead. Exact sums over its table of cosines gave these spots.
#[test]
fn a_panicked_bot_looks_at_the_same_spot_to_the_last_bit() {
    let mut server = scripted(
        "local think, done = bots.think, false
        bots.think = function(full)
            think(full)
            if me.slot == 1 and me.time > 6.3 and not done then
                done = true
                local mind = wake()
                for _, case in ipairs({ { 2, 20 }, { 47, -64 }, { 137, -2 }, { 226, -62 } }) do
                    random_float = function() return case[2] end
                    body.yaw = case[1]
                    mind:clear_look_at()
                    panic(mind, 2)
                    host.print(cx, string.format('%.9g %.9g;', mind.look_x, mind.look_y))
                end
            end
        end",
    );
    server.eng.cvar_set_string(CvarRef::Name("bot_debug"), "4");
    server.run(6.2);
    let bot = server.game.players.get_mut(&1).unwrap().bot.as_mut();
    let bot = bot.unwrap();
    let mut profile = (*bot.profile).clone();
    profile.skill = 1.0;
    bot.profile = profile.into();
    server.eng.ent_mut(1).unwrap().origin = [140.942_3, 1000.0, 1.0];
    server.eng.ent_mut(2).unwrap().origin = [140.942_3, 0.0, 1.0];
    server.run(6.5);
    let said = server.eng.prints.join("");
    for (spot, side) in [
        ("162.784119 900.399963;", "right"),
        ("118.438583 883.798218;", "behind"),
        ("73.6799469 925.560242;", "left"),
        ("27.0850773 971.799316;", "ahead"),
    ] {
        assert!(said.contains(spot), "{side}: {said}");
    }
}

/// CCSBot::TakeDamage: a bot that fights an enemy in sight panics only by a chance that its skill
/// lowers.
#[test]
fn a_bot_that_fights_panics_by_its_skill() {
    let panics = |skill: f32, sees_enemy: bool| {
        let mut server = scripted(&format!(
            "bots.think = function()
                body.is_attacking, wake().is_enemy_visible = true, {sees_enemy}
            end"
        ));
        server.eng.cvar_set_string(CvarRef::Name("bot_debug"), "4");
        server.run(6.5);
        let bot = server.game.players.get_mut(&1).unwrap().bot.as_mut();
        let bot = bot.unwrap();
        let mut profile = (*bot.profile).clone();
        profile.skill = skill;
        bot.profile = profile.into();
        // Nobody sees through it.
        let wall = ([-9999.0, 450.0, -9999.0], [9999.0, 550.0, 9999.0]);
        server.eng.walls.push(wall);
        let hits = (1..=40).map(|n| {
            server.eng.set_time(6.0 * n as f32 + 6.5);
            hit(&mut server)
        });
        hits.sum::<usize>()
    };
    assert_eq!(panics(1.0, false), 40, "it does not see its enemy");
    assert_eq!(panics(1.0, true), 0);
    let some = panics(0.0, true);
    assert!((8..32).contains(&some), "about every second time: {some}");
}

/// MoveToState::OnUpdate: a bot gives up the chase when the enemy is dead or gone.
#[test]
fn a_bot_no_longer_chases_an_enemy_that_is_dead_or_gone() {
    let chase = |end: fn(&mut Server)| {
        let mut server = scripted(
            "local think, begun = bots.think, false
            bots.think = function(full)
                if me.slot ~= 1 or me.time < 6.05 or me.time > 6.55 then
                    think(full)
                elseif not begun then
                    begun, body.enemy = true, 2
                    wake():go_after_enemy(2)
                    body.enemy = 0
                end
            end",
        );
        server.eng.cvar_set_string(CvarRef::Name("bot_debug"), "4");
        server.run(6.3);
        end(&mut server);
        server.run(7.0);
        let said = server.eng.prints.join("");
        assert!(said.contains("-> MoveTo"), "{said}");
        said.contains("The enemy I was chasing was killed - giving up.")
    };
    assert!(!chase(|_| ()));
    assert!(chase(|server| server.eng.ent_mut(2).unwrap().deadflag = 2));
    assert!(chase(|server| server
        .game
        .client_disconnect(&mut server.eng, 2)));
}

/// AttackState::OnUpdate: a bot that retreats forgets its enemy. In the same update it still goes
/// after that enemy, or turns to it as its attacker.
#[test]
fn a_bot_that_just_retreated_still_remembers_whom_it_fought() {
    let after_retreat = |has_seen_enemy: bool| {
        let mut server = scripted(&format!(
            "local think, done = bots.think, false
            host.retreat_spot = function() return true end
            host.is_player_visible = function() return true end
            bots.think = function(full)
                if me.slot ~= 1 or me.time < 6.05 or done then
                    return think(full)
                end
                done = true
                local mind = wake()
                mind:attack(2)
                body.attacker, body.attacked_timestamp = 2, me.time
                mind.retreat_timer, mind.pinned_down_timestamp = 0, 0
                mind.is_enemy_visible, mind.has_seen_enemy = false, {has_seen_enemy}
                body.last_saw_enemy = me.time
                mind:update_attack()
                host.print(cx, 'chased ' .. body.chased .. ' enemy ' .. body.enemy .. ';')
            end"
        ));
        server.eng.cvar_set_string(CvarRef::Name("bot_debug"), "4");
        server.run(6.3);
        let said = server.eng.prints.join("");
        assert!(said.contains("Retreating to a safe spot!"), "{said}");
        said
    };
    let said = after_retreat(false);
    assert!(said.contains("chased 2 enemy 0;"), "{said}");
    let said = after_retreat(true);
    assert!(said.contains("Switching targets to retaliate"), "{said}");
    assert!(said.contains("enemy 2;"), "{said}");
}

/// CCSBot::OnEvent: a bot with a knife runs at its enemy that fires.
#[test]
fn a_bot_with_a_knife_runs_at_its_enemy_that_shoots() {
    const PISTOL: usize = 2;
    const KNIFE: usize = 3;
    let runs = |enemy: i32, slot: usize| {
        let mut server = Server::start(Some(&eight()), &[("bot_quota", "2")]);
        server.run(6.0);
        let player = server.game.players.get_mut(&1).unwrap();
        assert!(player.items[slot].is_some());
        player.active = player.items[slot];
        let body = &mut player.bot.as_mut().unwrap().body;
        (body.enemy, body.running) = (enemy, false);
        let bots = &mut server.game.state.bots;
        bots.on_player_event(&Default::default(), &mut server.eng, 2, Deed::Fired);
        let World {
            state,
            mut actors,
            eng,
        } = server.world();
        crate::player::think::post_think(state, &mut actors, eng, 2);
        server.game.players[&1].bot.as_ref().unwrap().body.running
    };
    assert!(runs(2, KNIFE));
    assert!(!runs(0, KNIFE), "somebody else shoots");
    assert!(!runs(2, PISTOL));
}

/// CCSBot::OnEvent: a sniper that hears a step near it takes its pistol first and then draws where
/// the noise was, so the Glock's animation has the first number.
#[test]
fn a_sniper_takes_its_pistol_before_it_notes_the_near_step() {
    let cvars = [("bot_quota", "2"), ("bot_allow_rogues", "0")];
    let mut server = face_to_face(&cvars);
    server.eng.ent_mut(2).unwrap().velocity = [0.0; 3];
    for item in ["weapon_awp", "weapon_glock18"] {
        server.give(1, item);
    }
    let awp = server.primary(1);
    let me = server.eng.ent(1).unwrap().origin;
    let walker = server.eng.ent_mut(2).unwrap();
    walker.modelindex = 1;
    walker.origin = [me[0] + 200.0, me[1], me[2]];
    walker.velocity = [250.0, 0.0, 0.0];
    walker.flags |= crate::player::FL_ONGROUND;
    let mut step = |seed: i32| {
        let random = gs_engine::random::EngineRandom::from_idum(-seed);
        let first = random.clone().random_long(0, 1);
        server.eng.random = random;
        // A bot changes its weapon every five seconds at most.
        server.eng.set_time(20.0 + 6.0 * seed as f32);
        let bot = server.game.players.get_mut(&1).unwrap();
        bot.active = Some(awp);
        let weapon = server.game.state.weapons.get(awp);
        let bot = &server.game.players[&1];
        server.game.state.bots.meet(1, bot, weapon);
        server.game.player_post_think(&mut server.eng, 2);
        (
            server.eng.ent(1).unwrap().weaponanim,
            [11, 8][first as usize],
        )
    };
    let (drawn, first): (Vec<i32>, Vec<i32>) = (1..=8).map(&mut step).unzip();
    assert_eq!(drawn, first);
}

/// One bot, the human 2 of its team and the human 3 of the other one, who all can use the radio.
fn with_humans(lua: &str) -> Server {
    let mut server = scripted(lua);
    server.eng.cvar_set_string(CvarRef::Name("bot_quota"), "1");
    server
        .eng
        .cvar_set_string(CvarRef::Name("mp_autoteambalance"), "0");
    server.run(6.0);
    let teams = match server.game.players[&1].team {
        Some(Team::Terrorist) => ["1", "2"],
        _ => ["2", "1"],
    };
    server.human(2, teams[0]);
    server.human(3, teams[1]);
    server.run(7.0);
    for ent in 1..=3 {
        server.game.players.get_mut(&ent).unwrap().radio_messages = 60;
        assert!(server.lives(ent));
    }
    server
}

/// The order that the bot has after `ent` says `alias` two seconds later.
fn order(server: &mut Server, ent: u16, alias: &str) -> Option<(i32, Option<u16>)> {
    let listeners = &mut server.game.state.bots.listeners;
    listeners.get_mut(&1).unwrap().order = None;
    let now = server.eng.now;
    server.eng.set_time(now + 2.0);
    assert!(server.game.client_command(&mut server.eng, ent, alias));
    let order = server.game.state.bots.listeners[&1].order;
    order.map(|order| (order.event, order.subject))
}

/// CCSBot::OnEvent.
#[test]
fn a_bot_hears_the_orders_of_the_humans_of_its_team() {
    let mut server = with_humans("bots.think = function() end");
    for (alias, event) in [("coverme", 1), ("go", 8), ("report", 13), ("enemydown", 23)] {
        assert_eq!(
            order(&mut server, 2, alias),
            Some((event, Some(2))),
            "{alias}"
        );
        assert_eq!(order(&mut server, 3, alias), None, "{alias} of the enemy");
    }
    for answer in ["roger", "negative", "reportingin"] {
        assert_eq!(order(&mut server, 2, answer), None, "{answer}");
    }
    let free_for_all = CvarRef::Name("mp_freeforall");
    server.eng.cvar_set_string(free_for_all, "1");
    assert_eq!(order(&mut server, 2, "go"), None);
    server.eng.cvar_set_string(free_for_all, "0");

    // Who speaks is gone, the order stays.
    assert!(order(&mut server, 2, "followme").is_some());
    server.game.client_disconnect(&mut server.eng, 2);
    let order = server.game.state.bots.listeners[&1].order.unwrap();
    assert_eq!((order.event, order.subject), (5, None));
}

/// The rogue question of the original comes for a slot without a line too, but not for the commands
/// of a spectator, whom IsPlayer leaves out.
#[test]
fn every_radio_message_of_a_player_asks_a_bot_whether_it_is_a_rogue() {
    let mut server = with_humans("bots.think = function() end");
    server.eng.set_time(100.0);
    assert!(server.game.client_command(&mut server.eng, 2, "radio1"));
    let pick = |server: &mut Server| {
        let before = server.eng.draws;
        let pick = "menuselect 8";
        assert!(server.game.client_command(&mut server.eng, 2, pick));
        server.eng.draws - before
    };
    assert_eq!(pick(&mut server), 2);
    server.eng.set_time(200.0);
    server.eng.ent_mut(2).unwrap().flags |= crate::player::FL_SPECTATOR;
    assert_eq!(pick(&mut server), 0);
    let before = server.eng.draws;
    let bots = &mut server.game.state.bots;
    bots.on_player_event(
        &Default::default(),
        &mut server.eng,
        2,
        Deed::Silent {
            event: 0,
            other: None,
        },
    );
    assert_eq!(server.eng.draws, before);
}

/// What the bot does, printed after each look at the radio.
const OBEYS: &str = "
    bots.think = function()
        local mind = wake()
        mind.state = bots.HUNT -- it does not buy any more
        if me.order ~= 0 then mind:respond_to_radio_commands() end
        host.print(cx, string.format('%d leader %d task %d;', me.order, body.leader, mind.task))
    end";

/// What the bot says about itself `seconds` after the human's order.
fn after(server: &mut Server, alias: &str, seconds: f32) -> String {
    assert!(order(server, 2, alias).is_some());
    let end = server.eng.now + seconds;
    server.run(end);
    server.eng.prints.last().cloned().unwrap_or_default()
}

/// CCSBot::RespondToRadioCommands.
#[test]
fn a_bot_follows_a_human_that_calls_it_after_its_reaction_time() {
    let mut server = with_humans(OBEYS);
    server.eng.cvar_set_string(CvarRef::Name("bot_debug"), "4");
    server
        .eng
        .cvar_set_string(CvarRef::Name("bot_allow_rogues"), "0");
    set_reaction_time(&mut server, 0.5);
    server.run(40.0);
    // 1 + 2 * 0.5 seconds.
    assert!(after(&mut server, "followme", 1.8).contains("leader 0 "));
    let end = server.eng.now + 0.5;
    server.run(end);
    assert!(server.eng.prints.last().unwrap().contains("leader 2 "));

    // It leaves the human after "go", and does not follow it on its own for a minute.
    assert!(after(&mut server, "go", 2.5).contains("leader 0 "));
    let free_from = server.game.players[&2].allow_auto_follow_time;
    assert!(
        (free_from - server.eng.now - 59.5).abs() < 0.7,
        "{free_from}"
    );
}

/// A profile without teamwork makes a rogue of the bot each time it is asked.
#[test]
fn a_rogue_bot_obeys_nobody() {
    let mut server = with_humans(OBEYS);
    server.eng.cvar_set_string(CvarRef::Name("bot_debug"), "4");
    server
        .eng
        .cvar_set_string(CvarRef::Name("bot_allow_rogues"), "1");
    server.run(40.0);
    assert!(after(&mut server, "followme", 6.0).contains("leader 0 "));
    assert_eq!(server.game.state.bots.listeners[&1].order, None);
}

/// FollowState::OnUpdate, with CNavArea::Draw: with `bot_debug` on, the areas found near the leader
/// are drawn in red for two seconds.
#[test]
fn bot_debug_draws_the_areas_a_follower_may_walk_to() {
    let drawn = |debug: &str| {
        let mut server = with_humans(
            "local done = false
            bots.think = function()
                if not done and host.follow_area(cx, 2, 400, true) ~= 0 then done = true end
            end",
        );
        server
            .eng
            .cvar_set_string(CvarRef::Name("bot_debug"), debug);
        server.game.state.hostage_beam_sprite = 7;
        let v = server.eng.ent_mut(2).unwrap();
        (v.origin, v.velocity) = ([0.0, 0.0, 36.0], [0.0; 3]);
        let mesh = &mut server.game.state.bots.map.nav;
        let mut area = mesh.new_flat_area([-50.0, -50.0, 0.0], [50.0, 50.0, 0.0]);
        area.attributes = gs_nav::ATTR_CROUCH | gs_nav::ATTR_PRECISE;
        mesh.add_area(area);
        server.eng.sent.clear();
        let end = server.eng.now + 0.5;
        server.run(end);
        let mut sent = std::mem::take(&mut server.eng.sent);
        sent.retain(|&(_, msg, _)| msg == crate::consts::SVC_TEMPENTITY);
        sent
    };
    assert_eq!(drawn("0"), []);
    let (nw, ne, se, sw) = (
        [-48.0, -48.0, 4.0],
        [48.0, -48.0, 4.0],
        [48.0, 48.0, 4.0],
        [-48.0, 48.0, 4.0],
    );
    let (up, down, left, right) = (
        [0.0, -8.0, 4.0],
        [0.0, 8.0, 4.0],
        [-8.0, 0.0, 4.0],
        [8.0, 0.0, 4.0],
    );
    let lines = [
        (nw, ne),
        (ne, se),
        (se, sw),
        (sw, nw),
        (nw, se),
        (up, down),
        (left, right),
    ];
    let beams: Vec<_> = lines
        .into_iter()
        .map(|(from, to): ([f32; 3], [f32; 3])| {
            let mut body = vec![0]; // TE_BEAMPOINTS
            body.extend(
                [from, to]
                    .concat()
                    .into_iter()
                    .flat_map(crate::decal::coord),
            );
            body.extend([7, 0, 0, 0, 2, 10, 0, 255, 0, 0, 255, 0]);
            (MsgDest::Pvs(from), crate::consts::SVC_TEMPENTITY, body)
        })
        .collect();
    assert_eq!(drawn("1"), beams);
}

/// CCSBot::SendRadioMessage: the bot opens the menu and picks the line.
#[test]
fn a_bot_says_its_line_through_the_menu_and_closes_it() {
    let mut server = with_humans("bots.think = function() end");
    server.game.ids = crate::player::usermsg::link(&mut server.eng);
    server.eng.sent.clear();
    super::radio::send_radio_message(&mut server.world(), 1, 5);
    let audio = server.game.ids.get(Msg::SendAudio);
    let sent = server.eng.sent.iter().filter(|(_, kind, _)| *kind == audio);
    let heard: Vec<_> = sent.map(|(dest, _, body)| (*dest, &body[..])).collect();
    let body = &b"\x01%!MRAD_FOLLOWME\0\x64\0"[..];
    assert_eq!(heard, [(MsgDest::One(1), body), (MsgDest::One(2), body)]);
    let bot = &server.game.players[&1];
    assert!(bot.menu == crate::player::Menu::Off);
    assert_eq!(bot.radio_messages, 59);
    let (now, team) = (server.eng.now, bot.team.unwrap());
    let bots = &server.game.state.bots;
    assert_eq!(bots.radio_message_interval(now + 3.0, 5, team), 3.0);
}

/// CBasePlayer::Radio.
#[test]
fn the_radio_text_names_the_place_of_the_speaker() {
    let mesh = mesh("TSpawn", "CTSpawn");
    let mut server = Server::start_with(None, &[], &[("maps/test.nav", &mesh)]);
    server.game.ids = crate::player::usermsg::link(&mut server.eng);
    server.human(1, "1");
    server.game.players.get_mut(&1).unwrap().radio_messages = 60;
    for (info, fallback, expected) in [
        ("1", "1", "1\0#Game_radio\0human 1\0#Go_go_go"),
        (
            "2",
            "0",
            "1\0#Game_radio_location\0human 1\0TSpawn\0#Go_go_go",
        ),
        (
            "2",
            "1",
            "1\0\x03%s1\x01 @ \x04%s2\x01 (RADIO): %s3\0human 1\0TSpawn\0#Go_go_go",
        ),
    ] {
        let cvars = [
            ("mp_location_area_info", info),
            ("mp_chat_loc_fallback", fallback),
        ];
        for (name, value) in cvars {
            server.eng.cvar_set_string(CvarRef::Name(name), value);
        }
        let now = server.eng.now;
        server.eng.set_time(now + 2.0);
        server.eng.sent.clear();
        assert!(server.game.client_command(&mut server.eng, 1, "go"));
        let text_msg = server.game.ids.get(Msg::TextMsg);
        let mut sent = server.eng.sent.iter();
        let (_, _, body) = sent.find(|(_, kind, _)| *kind == text_msg).unwrap();
        assert_eq!((body[0], text(&body[1..])), (5, expected));
    }
}

/// UTIL_DPrintf: a developer reads the team, not the name, of a bot that spawns where it can not
/// buy. A `developer` below 0 is not one.
#[test]
fn a_bot_outside_its_buy_zone_tells_a_developer_its_team() {
    let said = |developer: &str| {
        let mut server = scripted(
            "local told = {}
            bots.think = function()
                if not told[me.slot] then host.spawned_outside_buy_zone(cx) end
                told[me.slot] = true
            end",
        );
        server.eng.cvar_register("developer", developer, 0);
        server.run(6.0);
        let prints = server.eng.prints.join("");
        let bots = prints.lines().filter(|l| l.contains("outside of a buy"));
        let mut teams: Vec<_> = bots
            .map(|line| line.split(" (").next().unwrap_or("").to_string())
            .collect();
        teams.sort();
        teams
    };
    assert_eq!(
        said("1"),
        ["CT", "Terrorist"].map(|team| format!("{team} bot spawned outside of a buy zone"))
    );
    assert!(said("-1").is_empty());
}

/// CCSBotManager::StartFrame, with UTIL_DrawBox: `bot_debug 5` draws the twelve edges of each zone,
/// every one in both directions.
#[test]
fn bot_debug_five_draws_the_zones() {
    let drawn = |debug: &str| {
        let mut server = Server::start(None, &[("bot_quota", "0"), ("bot_debug", debug)]);
        server.game.state.hostage_beam_sprite = 7;
        server.game.state.bots.map.zones = vec![super::zones::Zone {
            extent: gs_nav::Extent {
                lo: [1.0, 2.0, 3.0],
                hi: [11.0, 12.0, 13.0],
            },
            ..Default::default()
        }];
        server.eng.sent.clear();
        server.run(server.eng.now + 0.05);
        let mut sent = std::mem::take(&mut server.eng.sent);
        sent.retain(|&(_, msg, _)| msg == crate::consts::SVC_TEMPENTITY);
        sent
    };
    assert_eq!(drawn("4"), []);
    let (a, b, c, d) = ([1.0, 2.0], [11.0, 2.0], [11.0, 12.0], [1.0, 12.0]);
    let at = |[x, y]: [f32; 2], z| [x, y, z];
    let mut edges = Vec::new();
    for z in [3.0, 13.0] {
        edges.extend([(a, b), (b, c), (c, d), (d, a)].map(|(from, to)| (at(from, z), at(to, z))));
    }
    edges.extend([a, b, c, d].map(|corner| (at(corner, 3.0), at(corner, 13.0))));
    let both_ways = edges
        .iter()
        .flat_map(|&(from, to)| [(from, to), (to, from)]);
    let beams: Vec<_> = both_ways
        .map(|(from, to)| {
            let mut body = vec![0]; // TE_BEAMPOINTS
            body.extend(
                [from, to]
                    .concat()
                    .into_iter()
                    .flat_map(crate::decal::coord),
            );
            body.extend([7, 0, 0, 0, 1, 10, 0, 255, 100, 0, 255, 0]);
            (
                gs_hooks::surface::MsgDest::Pvs(from),
                crate::consts::SVC_TEMPENTITY,
                body,
            )
        })
        .collect();
    assert_eq!(beams.len(), 24);
    assert_eq!(drawn("5"), beams);
}

/// CBotManager::StartFrame: `bot_debug 5` draws each smoke cloud the bots know of, a post of 50
/// units and two half circles of 115, before the bots think.
#[test]
fn bot_debug_five_draws_the_smoke_clouds() {
    let drawn = |debug: &str| {
        let mut server = Server::start(None, &[("bot_quota", "0"), ("bot_debug", debug)]);
        server.game.state.hostage_beam_sprite = 7;
        server.game.state.bots.smokes.add(60, [100.0, 200.0, 300.0]);
        server.eng.sent.clear();
        server.run(server.eng.now + 0.05);
        let mut sent = std::mem::take(&mut server.eng.sent);
        sent.retain(|&(_, msg, _)| msg == crate::consts::SVC_TEMPENTITY);
        sent
    };
    assert_eq!(drawn("4"), []);
    let beam = |from: [f32; 3], to: [f32; 3], color: [u8; 3]| {
        let mut body = vec![0]; // TE_BEAMPOINTS
        body.extend(
            [from, to]
                .concat()
                .into_iter()
                .flat_map(crate::decal::coord),
        );
        body.extend([7, 0, 0, 0, 1, 10, 0, color[0], color[1], color[2], 255, 0]);
        (
            gs_hooks::surface::MsgDest::Pvs(from),
            crate::consts::SVC_TEMPENTITY,
            body,
        )
    };
    let (x, y, z) = (100.0_f32, 200.0_f32, 300.0_f32);
    // The x87 product is not rounded before the sum; the float store rounds once.
    let at = |center: f32, f: f32| (115.0 * f64::from(f) + f64::from(center)) as f32;
    let mut beams = vec![beam([x, y, z], [x, y, z + 50.0], [255, 100, 0])];
    let mut last = [115.0 + x, y, z];
    for step in 0..9 {
        let angle = step as f32 * 22.5;
        let (cos, sin) = (gs_nav::bot_cos(angle), gs_nav::bot_sin(angle));
        let edge = [at(x, cos), y, at(z, sin)];
        beams.push(beam(edge, last, [255, 50, 0]));
        last = edge;
    }
    let mut last = [x, 115.0 + y, z];
    for step in 0..9 {
        let angle = step as f32 * 22.5;
        let (cos, sin) = (gs_nav::bot_cos(angle), gs_nav::bot_sin(angle));
        let edge = [x, at(y, cos), at(z, sin)];
        beams.push(beam(edge, last, [255, 50, 0]));
        last = edge;
    }
    assert_eq!(drawn("5"), beams);
}

/// Set up a trigger whose first end-of-frame update copies `source` to `moved`.
fn setorigin_waiting_for_end_frame(server: &mut Server) {
    let (trigger, source, moved) = (10, 11, 12);
    for (ent, targetname, origin) in [
        (source, "source", [10.0, 20.0, 30.0]),
        (moved, "moved", [100.0, 200.0, 300.0]),
    ] {
        let v = server.eng.ent_mut(ent).expect("a map edict");
        v.classname = "info_target".into();
        v.targetname = targetname.into();
        v.origin = origin;
    }
    for (key, value) in [
        ("classname", "trigger_setorigin"),
        ("target", "moved"),
        ("copypointer", "source"),
    ] {
        server.game.key_value(&mut server.eng, trigger, key, value);
    }
    assert!(server.game.spawn(&mut server.eng, trigger));
    crate::trigger_setorigin::use_entity(
        &mut server.game.state,
        &server.eng,
        trigger,
        crate::kind::UseType::On,
    );
}

/// StartFrame ends with EndFrame only after TheBots->StartFrame has supplied every command. A map
/// update therefore sees the state after bots, not before them.
#[test]
fn end_frame_waits_for_all_bot_commands() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "1")]);
    server.run(1.0);
    setorigin_waiting_for_end_frame(&mut server);
    let before = [100.0, 200.0, 300.0];
    let after = [10.0, 20.0, 30.0];

    // A bot does not necessarily have a move on this exact first frame.  Re-arm the one-shot
    // trigger after each empty tail, then inspect the state immediately after an actual command
    // and before the final None that runs EndFrame.
    let mut saw_command = false;
    for _ in 0..100 {
        server.eng.set_time(server.eng.now + 0.01);
        server.game.start_frame(&mut server.eng);
        if server.game.next_player_move(&mut server.eng).is_some() {
            assert_eq!(server.eng.ent(12).unwrap().origin, before);
            while server.game.next_player_move(&mut server.eng).is_some() {}
            assert_eq!(server.eng.ent(12).unwrap().origin, after);
            saw_command = true;
            break;
        }
        server.eng.set_origin(12, before);
        crate::trigger_setorigin::use_entity(
            &mut server.game.state,
            &server.eng,
            10,
            crate::kind::UseType::On,
        );
    }
    assert!(saw_command, "a bot command within one second");
}

/// A game ending while the bot commands are being pulled does not cancel StartFrame's already
/// reached EndFrame tail. The next frame, which begins game-over, still returns before bots and
/// EndFrame.
#[test]
fn a_game_over_during_bot_commands_still_reaches_end_frame() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "1")]);
    server.run(1.0);

    // Wait for a frame in which this bot actually gives the engine a command.  Before the
    // trigger exists, the empty EndFrame tails do not affect this test.
    let mut command = None;
    for _ in 0..100 {
        server.eng.set_time(server.eng.now + 0.01);
        server.game.start_frame(&mut server.eng);
        command = server.game.next_player_move(&mut server.eng);
        if command.is_some() {
            break;
        }
    }
    let command = command.expect("a bot command within one second");
    assert_eq!(command.ent, server.bots()[0].0);
    setorigin_waiting_for_end_frame(&mut server);
    let now = server.eng.now;
    server
        .game
        .rules
        .go_to_intermission(&mut server.eng, &Default::default(), now);
    while server.game.next_player_move(&mut server.eng).is_some() {}

    assert_eq!(server.eng.ent(12).unwrap().origin, [10.0, 20.0, 30.0]);
}

/// The beams (UTIL_DrawBeamPoints) in what was sent: the ends in eighths of a unit, the lifetime
/// and the color.
fn beams(server: &mut Server) -> Vec<([i16; 6], u8, [u8; 3])> {
    let sent = std::mem::take(&mut server.eng.sent).into_iter();
    let beams = sent.filter(|(_, msg, _)| *msg == crate::consts::SVC_TEMPENTITY);
    beams
        .map(|(_, _, body)| {
            assert_eq!((body[0], &body[13..17]), (0, &[7, 0, 0, 0][..]), "a beam");
            let ends =
                std::array::from_fn(|i| i16::from_le_bytes([body[1 + 2 * i], body[2 + 2 * i]]));
            (ends, body[17], [body[20], body[21], body[22]])
        })
        .collect()
}

/// A beam as `beams` returns it.
fn beam(from: [f32; 3], to: [f32; 3], lifetime: u8, color: [u8; 3]) -> ([i16; 6], u8, [u8; 3]) {
    let ends = [from, to].concat();
    let ends = std::array::from_fn(|i| i16::from_le_bytes(crate::decal::coord(ends[i])));
    (ends, lifetime, color)
}

/// CCSBotManager::LoadNavigationMap: the manager tries once for a level, also when that fails, so
/// SpawnBot says nothing more about it.
#[test]
fn a_missing_mesh_is_reported_once_for_a_level() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "3")]);
    server.eng.walls = walled_floor();
    server.run(60.0);
    assert_eq!(server.bots().len(), 3);
    let lines = server.eng.prints.iter();
    let errors: Vec<_> = lines.filter(|line| line.contains(".nav")).collect();
    assert_eq!(
        errors,
        [
            "ERROR: Failed to load 'maps/test.nav' file navigation map!\n",
            "Navigation file 'cstrike/maps/test.nav' saved.\n",
        ]
    );
}

/// CCSBotManager::MonitorBotCVars, with DrawDanger: every 0.3 seconds a beam on each area where a
/// Terrorist (red) or a CT (blue) died.
#[test]
fn bot_show_danger_draws_the_dangerous_areas() {
    let drawn = |show: &str| {
        let cvars = [("bot_quota", "0"), ("bot_show_danger", show)];
        let mut server = Server::start_with(None, &cvars, &[("maps/test.nav", &mesh("", ""))]);
        server.game.state.hostage_beam_sprite = 7;
        let map = &mut server.game.state.bots.map;
        let [first, second] = [0.0, 1000.0].map(|y| map.nav.area_at([0.0, y, 36.0], 120.0));
        let now = server.eng.now;
        map.danger.increase(first.expect("an area"), 0, 20.0, now);
        map.danger.increase(second.expect("an area"), 1, 40.0, now);
        server.eng.sent.clear();
        server.run(now + 0.25);
        beams(&mut server)
    };
    assert_eq!(drawn("0"), []);
    // One look at the cvars in that time. The danger fades by 1/120 a second.
    let [(red_ends, 3, [255, 0, 0]), (blue_ends, 3, [0, 0, 255])] = drawn("1")[..] else {
        panic!("a red and a blue beam, got {:?}", drawn("1"));
    };
    assert_eq!(red_ends[..5], [0, 0, 0, 0, 0]);
    assert_eq!(blue_ends[..5], [0, 8000, 0, 0, 8000]);
    assert!((1595..=1600).contains(&red_ends[5]), "{red_ends:?}");
    assert!((3195..=3200).contains(&blue_ends[5]), "{blue_ends:?}");
}

/// CCSBotManager::ClientDisconnect, which the original calls also in the intermission: the flags of
/// a bot that left are FL_DORMANT alone.
#[test]
fn a_bot_that_leaves_in_the_intermission_is_dormant() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "1")]);
    server.run(6.0);
    let now = server.eng.now;
    server
        .game
        .rules
        .go_to_intermission(&mut server.eng, &Default::default(), now);
    assert_eq!(server.eng.ent(1).unwrap().flags & crate::FL_DORMANT, 0);
    server.game.client_disconnect(&mut server.eng, 1);
    assert_eq!(server.eng.ent(1).unwrap().flags, crate::FL_DORMANT);
}

/// What `bot_traceview` draws for everybody in one think of a bot that `bot_stop` holds still: This
/// comes before that cvar.
fn traceview(server: &mut Server, value: &str) -> Vec<([i16; 6], u8, [u8; 3])> {
    server.game.state.hostage_beam_sprite = 7;
    server.eng.cvar_set_string(CvarRef::Name("bot_stop"), "1");
    server
        .eng
        .cvar_set_string(CvarRef::Name("bot_traceview"), value);
    server.eng.sent.clear();
    server.run(server.eng.now + 0.05);
    beams(server)
}

/// The line is 2000 units from the gun along the view, in the color of the team, and nothing with a
/// teammate in the way.
#[test]
fn bot_traceview_101_draws_the_line_of_fire() {
    let mut server = Server::start_with(
        Some(&eight()),
        &[("bot_quota", "3")],
        &[("maps/test.nav", &mesh("", ""))],
    );
    server.run(6.0);
    for ent in 1..=3 {
        let v = server.eng.ent_mut(ent).unwrap();
        v.punchangle = [0.0, 10.0, 0.0];
        v.v_angle = [0.0, 20.0, 0.0];
    }
    for value in ["0", "100"] {
        assert_eq!(
            traceview(&mut server, value),
            [],
            "nobody watches on the server"
        );
    }
    let drawn = traceview(&mut server, "101");
    // The view moved in this think, before the beam.
    let expected: Vec<_> = (1..=3)
        .map(|ent| {
            let v = server.eng.ent(ent).unwrap();
            let sum = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|i| a[i] + b[i]);
            let [forward, ..] = crate::make_vectors(sum(v.v_angle, v.punchangle));
            let gun = sum(v.origin, v.view_ofs);
            let color = match server.game.players[&ent].team {
                Some(Team::Terrorist) => [255, 0, 0],
                _ => [0, 50, 255],
            };
            beam(gun, sum(gun, forward.map(|c| 2000.0 * c)), 1, color)
        })
        .collect();
    assert_eq!(drawn, expected);
    let team = |ent: u16| server.game.players[&ent].team;
    let friend = if team(1) == team(2) { 2 } else { 3 };
    let hit = crate::double::TraceBlock {
        hit: friend,
        fraction: 0.5,
        ..Default::default()
    };
    server.eng.trace_blocks = vec![hit];
    let blocked = traceview(&mut server, "101");
    assert!(blocked
        .iter()
        .all(|(ends, ..)| ends[..3] != expected[0].0[..3]));
}

/// CCSBot::DrawApproachPoints.
#[test]
fn bot_traceview_3_draws_the_approach_points() {
    let mut server = behind_a_crate();
    server.eng.walls.clear();
    let nav = &server.game.state.bots.map.nav;
    let area = nav.area_at([0.0, 0.0, 36.0], 120.0);
    find_approach_points(&mut server.world(), 1, [0.0, 0.0, 36.0], area);
    assert_eq!(traceview(&mut server, "2"), []);
    let point = beam([350.0, 0.0, 0.0], [350.0, 0.0, 50.0], 3, [0, 255, 255]);
    assert_eq!(traceview(&mut server, "3"), [point]);
}

/// The way through the area, and a line from where the bot sees a spot first to that spot.
#[test]
fn bot_traceview_5_draws_the_encounter_spots() {
    let mut nav = mesh("", "");
    // The first area after its id, flags, corners and connections: a hiding spot, no approach
    // areas, and the way from the other area back to it with the spot at 51 of 255.
    let mut tail = vec![1];
    tail.extend(9u32.to_le_bytes());
    tail.extend([200.0f32, 80.0, 0.0].into_iter().flat_map(f32::to_le_bytes));
    tail.extend([0, 0]);
    tail.extend(1u32.to_le_bytes());
    for dir in [2, 0] {
        tail.extend(2u32.to_le_bytes());
        tail.push(dir);
    }
    tail.push(1);
    tail.extend(9u32.to_le_bytes());
    tail.push(51);
    nav.splice(77..83, tail);
    let files: &[(&str, &[u8])] = &[("maps/test.nav", &nav)];
    let mut server = Server::start_with(Some(&eight()), &[("bot_quota", "1")], files);
    server.run(6.0);
    let nav = &server.game.state.bots.map.nav;
    let area = nav.area_at([0.0, 0.0, 36.0], 120.0).expect("an area");
    let gs_nav::Ray { from, to } = nav[area].encounters[0].path;
    assert_ne!(from, to);
    let bot = server
        .game
        .players
        .get_mut(&1)
        .unwrap()
        .bot
        .as_mut()
        .unwrap();
    bot.body.encounter_area = area.number() as i32;
    bot.body.encounter_index = 0;
    assert_eq!(traceview(&mut server, "4"), []);
    let first_seen = [0, 1, 2].map(|i| from[i] + 0.2 * (to[i] - from[i]));
    let expected = [
        beam(from, to, 3, [0, 0, 255]),
        beam(first_seen, [200.0, 80.0, 0.0], 3, [0, 255, 255]),
    ];
    assert_eq!(traceview(&mut server, "5"), expected);
}

/// CCSBot::FeelerReflexAdjustment, and the end of CCSBot::UpdatePathMovement, with DrawPath:
/// `bot_traceview 10` draws the feelers, the path, the point of it that is closest to the bot, and
/// its goals.
#[test]
fn bot_traceview_10_draws_the_feelers_and_the_path() {
    let nav = mesh("", "");
    let files: &[(&str, &[u8])] = &[("maps/test.nav", &nav)];
    let think = include_str!("../../../../lua/bots/think.lua");
    let think = format!(
        "{think}
        local walks = false
        bots.think = function(full)
            if me.x ~= -100 or full == 0 then return end
            local mind = wake()
            if not walks then
                body.last_known_area = host.area_at(cx, 100, 0, 36)
                mind:compute_path(body.last_known_area, true, 100, 0, 0, bots.FASTEST_ROUTE)
                walks = true
            end
            mind:follow_path(false)
        end"
    );
    let files = &[files[0], ("bots/think.lua", think.as_bytes())];
    let mut server = Server::start_with(Some(&eight()), &[("bot_quota", "1")], files);
    server.run(5.9);
    let v = server.eng.ent_mut(1).unwrap();
    (v.origin, v.view_ofs) = ([-100.0, 0.0, 36.0], [0.0, 0.0, 17.0]);
    let floor = ([-9999.0, -9999.0, -64.0], [9999.0, 9999.0, 0.0]);
    server.eng.walls.push(floor);
    assert_eq!(
        traceview(&mut server, "1"),
        [],
        "nobody watches on the server"
    );
    let drawn = traceview(&mut server, "10");
    let (green, orange, yellow, magenta) =
        ([0, 255, 0], [255, 75, 0], [255, 255, 0], [255, 0, 255]);
    let (near, goal, over_goal) = ([-100.0, 0.0, 0.0], [100.0, 0.0, 0.0], [100.0, 0.0, 50.0]);
    // BotSIN(0) is the entry 191 of the 255 in BotCOS's table, not quite zero.
    let sin = (191.0_f32 / 255.0 * 360.0).to_radians().cos();
    let (left, right) = ([-100.0 + 20.0 * sin, -20.0], [-100.0 - 20.0 * sin, 20.0]);
    let feeler = |[x, y]: [f32; 2]| {
        let to = [x + 50.0, y + 50.0 * sin, 18.1];
        beam([x, y, 18.1], to, 1, green)
    };
    let expected = [
        feeler(left),
        feeler(right),
        beam(near, goal, 2, orange),
        beam([-100.0, 0.0, 25.0], near, 1, green),
        beam([-75.0, 0.0, 0.0], [-125.0, 0.0, 0.0], 1, green),
        beam([-100.0, 25.0, 0.0], [-100.0, -25.0, 0.0], 1, green),
        beam(goal, over_goal, 1, yellow),
        beam(goal, over_goal, 1, magenta),
        beam([-100.0, 0.0, 36.0], over_goal, 1, magenta),
    ];
    assert_eq!(drawn, expected);
}

/// A watched bot says whom it follows on its own.
#[test]
fn a_bot_names_the_human_that_it_follows_on_its_own() {
    let mut server = with_humans(
        "human_to_follow = function() return 2 end
        bots.think = function(full)
            if me.time < 7.05 or full == 0 or body.leader ~= 0 then return end
            local mind = wake()
            mind.is_busy = function() return false end
            mind.allow_auto_follow_time = 0
            consider_following(mind)
        end",
    );
    let bot = server.game.players.get_mut(&1).unwrap().bot.as_mut();
    let bot = bot.expect("a bot");
    let mut profile = (*bot.profile).clone();
    profile.teamwork = 1.0;
    bot.profile = profile.into();
    server.game.state.bots.round_start_timestamp = 0.0;
    server.eng.cvar_set_string(CvarRef::Name("bot_debug"), "4");
    server.eng.prints.clear();
    server.run(7.5);
    let said = server.eng.prints.join("");
    assert!(said.contains(": Auto-Following human 2\n"), "{said}");
}

/// A floor under all spawn spots of `Server`, with a wall on each side of it.
fn walled_floor() -> Vec<([f32; 3], [f32; 3])> {
    vec![
        ([-64.0, -64.0, -100.0], [364.0, 1064.0, -36.0]),
        ([-80.0, -80.0, -36.0], [-64.0, 1080.0, 100.0]),
        ([364.0, -80.0, -36.0], [380.0, 1080.0, 100.0]),
        ([-64.0, -80.0, -36.0], [364.0, -64.0, 100.0]),
        ([-64.0, 1064.0, -36.0], [364.0, 1080.0, 100.0]),
    ]
}

#[test]
fn the_first_bot_on_a_map_without_a_mesh_learns_it_before_any_other_joins() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "2")]);
    server.eng.walls = walled_floor();

    server.run(0.15);
    assert_eq!(server.bots().len(), 1);
    assert!(server.command(&["bot_add"]));
    assert_eq!(
        server.bots().len(),
        1,
        "nobody joins while the map is learned"
    );

    while !server.eng.load_file("maps/test.nav").is_some() && server.eng.now < 60.0 {
        server.run(server.eng.now + 0.05);
    }
    assert!(
        server.eng.load_file("maps/test.nav").is_some(),
        "the mesh is saved"
    );
    assert!(
        server.game.state.bots.map.nav.areas().next().is_some(),
        "and loaded"
    );
    let restart = server.eng.cvar_get_float(CvarRef::Name("sv_restart"));
    assert_eq!(restart, 3.0, "the round starts again");

    server.run(server.eng.now + 2.0);
    assert_eq!(server.bots().len(), 2, "the quota goes on");
}

/// The `BotProgress` bodies sent so far.
fn progress(server: &Server) -> Vec<&[u8]> {
    let id = server.game.ids.get(Msg::BotProgress);
    let sent = server.eng.sent.iter().filter(|(_, kind, _)| *kind == id);
    sent.map(|(.., body)| &body[..]).collect()
}

/// UpdateSaveProcess and startProgressMeter.
#[test]
fn learning_shows_its_progress_and_tells_the_players_of_the_file() {
    let mut server = Server::start(Some(&eight()), &[]);
    server.eng.walls = walled_floor();
    server.human(8, "2");
    server.game.players.get_mut(&8).expect("joined").show_hints = true;
    assert!(server.command(&["bot_add_t"]));
    server.eng.sent.clear();

    while !server.eng.load_file("maps/test.nav").is_some() && server.eng.now < 60.0 {
        server.run(server.eng.now + 0.05);
    }

    let bodies = progress(&server);
    assert!(
        bodies.iter().any(|b| b[0] == 0 && b.ends_with(&[0])),
        "draw"
    );
    assert_eq!(bodies.last(), Some(&&[2u8][..]), "hidden at the end");
    // The restart that follows drops the hints not yet shown, so look at once.
    let shown = server.eng.sent.iter().any(|(dest, _, body)| {
        let text = String::from_utf8_lossy(body);
        *dest == MsgDest::One(8) && text.contains("Navigation file")
    });
    let mut queued = server.game.players[&8].hint_queue.texts().into_iter();
    assert!(
        shown || queued.any(|text| text.contains("Navigation file")),
        "the human gets the hint"
    );
}

/// No upkeep while the map is learned.
#[test]
fn a_learning_bot_runs_no_script_of_its_own() {
    let mut server = scripted("local bots = ... bots.think = function() bots.body.buttons = 1 end");
    server.eng.walls = walled_floor();
    // The bot's own thinks come between the frames of the game, which `run` does not count.
    server.run(0.3);
    assert!(server.lives(1), "upkeep is for the living");
    let mut pressed = 0;
    while !server.eng.load_file("maps/test.nav").is_some() && server.eng.now < 60.0 {
        let now = server.eng.now + 0.03;
        server.eng.set_time(now);
        server.game.start_frame(&mut server.eng);
        while let Some(cmd) = server.game.next_player_move(&mut server.eng) {
            pressed += usize::from(cmd.buttons & 1 != 0);
        }
        server.game.player_pre_think(&mut server.eng, 1);
    }
    assert_eq!(pressed, 0);
}

/// MaintainBotQuota does nothing while the map is learned.
#[test]
fn a_lower_quota_kicks_nobody_while_the_map_is_learned() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "2")]);
    // No floor under the first bot, so the map is never done.
    let far = 100_000.0;
    server.eng.walls = vec![([-far; 3], [far; 3])];
    server.run(0.15);
    server.eng.cvar_set_string(CvarRef::Name("bot_quota"), "0");

    server.run(5.0);

    assert_eq!(server.bots().len(), 1);
}

/// SetLearningMapFlag comes before StartLearnProcess, and only a saved mesh or a new level clears
/// it.
#[test]
fn a_map_stays_unlearned_when_the_learning_bot_leaves() {
    let mut server = Server::start(Some(&eight()), &[("bot_quota", "2")]);
    server.eng.walls = walled_floor();
    server.run(0.15);
    server.eng.sent.clear();
    assert!(server.command(&["bot_kick"]));
    server.kick();
    assert_eq!(progress(&server), [[2]], "the meter goes");

    server.eng.cvar_set_string(CvarRef::Name("bot_quota"), "2");
    server.run(3.0);
    assert!(server.command(&["bot_add"]));

    assert_eq!(server.bots().len(), 0);
    assert!(!server.eng.load_file("maps/test.nav").is_some());

    server.game.server_activate(&mut server.eng, 8);
    server.run(server.eng.now + 0.3);
    assert!(!server.bots().is_empty(), "a new level learns again");
}

/// GetGroundHeight fails, and the flag stays set.
#[test]
fn a_map_with_no_floor_under_the_first_bot_takes_no_other() {
    let mut server = Server::start(Some(&eight()), &[]);
    let far = 100_000.0;
    server.eng.walls = vec![([-far; 3], [far; 3])];
    assert!(server.command(&["bot_add"]));
    assert!(server.command(&["bot_add"]));
    assert_eq!(server.bots().len(), 1);
}

/// A server whose first bot has learned the map, with the restart done.
fn learned(cvars: &[(&str, &str)]) -> Server {
    let mut server = Server::start(Some(&eight()), cvars);
    server.eng.walls = walled_floor();
    learn_to_the_end(&mut server);
    server.run(server.eng.now + 4.0);
    server.eng.cvar_set_string(CvarRef::Name("sv_restart"), "0");
    server.eng.sent.clear();
    server.eng.prints.clear();
    server
}

/// Runs until the meter of the learning is hidden.
fn learn_to_the_end(server: &mut Server) {
    let stop = server.eng.now + 60.0;
    while progress(server).last() != Some(&&[2u8][..]) && server.eng.now < stop {
        server.run(server.eng.now + 0.05);
    }
}

/// CCSBotManager::ServerCommand, and CCSBot::Update,
#[test]
fn bot_nav_analyze_analyses_the_mesh_again_and_restarts_the_round() {
    let mut server = learned(&[("bot_quota", "1")]);

    assert!(server.command(&["bot_nav_analyze"]));
    assert_eq!(server.eng.prints.join(""), "", "the request says nothing");
    learn_to_the_end(&mut server);

    let bodies = progress(&server);
    assert_eq!(bodies[0], b"\x01#CZero_AnalyzingHidingSpots\0");
    assert_eq!(bodies.last(), Some(&&[2u8][..]));
    let said = server.eng.prints.join("");
    assert!(
        said.contains("Navigation file 'cstrike/maps/test.nav' saved.\n"),
        "{said}"
    );
    assert_eq!(server.eng.cvar_get_float(CvarRef::Name("sv_restart")), 3.0);
}

/// Only SpawnBot sets m_isLearningMap: bots join while a mesh is analysed.
#[test]
fn bots_join_while_a_mesh_is_analysed() {
    let mut server = learned(&[("bot_quota", "1")]);
    assert!(server.command(&["bot_nav_analyze"]));
    while progress(&server).is_empty() {
        server.run(server.eng.now + 0.05);
    }
    assert!(!server.game.state.bots.is_learning_map());
    assert!(server.command(&["bot_add"]));
    assert_eq!(server.bots().len(), 2);
}

/// CCSBot::Disconnect, and the flags that ServerActivate clears,
#[test]
fn a_new_level_forgets_a_request_to_analyse() {
    let mut server = learned(&[("bot_quota", "1")]);
    assert!(server.command(&["bot_nav_analyze"]));
    server.game.server_activate(&mut server.eng, 8);
    assert!(server.command(&["bot_add"]));
    server.run(server.eng.now + 1.0);
    assert!(
        progress(&server).is_empty(),
        "{:?} {:?}",
        progress(&server),
        server.eng.prints
    );
}

/// SaveNavigationMap returns when creat fails, and UpdateSaveProcess goes on: the hint and the text
/// are the same, nothing is loaded and nothing restarts.
#[test]
fn a_navigation_file_that_cannot_be_made_ends_the_learning_without_a_restart() {
    let mut server = Server::start(Some(&eight()), &[]);
    server.eng.walls = walled_floor();
    server.eng.nav_refused = true;
    assert!(server.command(&["bot_add"]));

    learn_to_the_end(&mut server);

    let said = server.eng.prints.join("");
    assert!(
        said.contains("Navigation file 'cstrike/maps/test.nav' saved.\n"),
        "{said}"
    );
    assert!(!said.contains("Size of bsp file"), "{said}");
    assert!(
        said.contains("\tNavigation file not found or access denied.\n"),
        "{said}"
    );
    assert!(server.eng.load_file("maps/test.nav").is_none());
    assert_eq!(server.eng.cvar_get_float(CvarRef::Name("sv_restart")), 0.0);
    assert!(!server.game.state.bots.is_learning_map());
}

/// HintMessageToAllPlayers comes before hideProgressMeter.
#[test]
fn the_hint_of_the_saved_file_goes_before_the_meter_is_hidden() {
    let mut server = Server::start(Some(&eight()), &[]);
    server.eng.walls = walled_floor();
    server.human(8, "2");
    server.game.players.get_mut(&8).expect("joined").show_hints = true;
    assert!(server.command(&["bot_add_t"]));
    server.eng.sent.clear();

    learn_to_the_end(&mut server);

    let hint = server.eng.sent.iter().position(|(dest, _, body)| {
        *dest == MsgDest::One(8) && String::from_utf8_lossy(body).contains("Navigation file")
    });
    let meter = server.game.ids.get(Msg::BotProgress);
    let hidden = server
        .eng
        .sent
        .iter()
        .position(|(_, kind, body)| *kind == meter && body[..] == [2]);
    assert!(hint.expect("the hint") < hidden.expect("hidden"));
}

/// CCSBot::Upkeep returns while any bot learns the map, and Update runs for the others.
#[test]
fn no_bot_does_its_upkeep_while_the_map_is_learned() {
    let mut server = scripted(
        "local bots = ... bots.think = function(full) \
         bots.body.buttons = full == 2 and 2 or 1 end",
    );
    server.run(0.5);
    // Another bot, which has no floor to learn from.
    server.game.state.bots.learning = Some(super::learn::Learning {
        ent: 5,
        learner: None,
        of_map: true,
    });
    let mut buttons = std::collections::BTreeSet::new();
    for _ in 0..30 {
        server.eng.set_time(server.eng.now + 0.03);
        server.game.start_frame(&mut server.eng);
        while let Some(cmd) = server.game.next_player_move(&mut server.eng) {
            buttons.insert(cmd.buttons);
        }
        server.game.player_pre_think(&mut server.eng, 1);
    }
    assert!(buttons.contains(&2), "Update runs: {buttons:?}");
    assert!(!buttons.contains(&1), "no upkeep: {buttons:?}");
}

#[test]
fn k1_fvec_visible_decides_where_a_grenade_toss_stops() {
    use super::senses::{Paths, Senses};
    use gs_hooks::{Status, PRIORITY_DEFAULT};
    // SAFETY: zero is a value of each field.
    let (senses, paths): (Senses, Paths) = unsafe { std::mem::zeroed() };
    let mut eng = Double::new(8);
    let mut hooks = gs_hooks::CombatHooks::default();
    hooks
        .fvec_visible
        .on_pre(PRIORITY_DEFAULT, |_, _, _| Status::Supercede(false));
    let spot = super::path::grenade_toss_target(&hooks, &mut eng, (0, &senses), &paths, 0, 1);
    assert_eq!(spot, None);
}

/// The senses of a bot of `team` at the origin.
fn bot_senses(team: i32) -> super::senses::Senses {
    // SAFETY: Senses is a repr(C) struct of numbers and bools, for which zero is a value.
    let mut senses: super::senses::Senses = unsafe { std::mem::zeroed() };
    senses.team = team;
    senses
}

/// The entities whose eyes the listeners are asked for.
fn eyes_asked(server: &mut Server) -> std::sync::Arc<std::sync::Mutex<Vec<u16>>> {
    let asked = std::sync::Arc::<std::sync::Mutex<Vec<u16>>>::default();
    let log = asked.clone();
    let hooks = server.game.combat_hooks_mut();
    hooks
        .eye_position
        .on_pre(gs_hooks::PRIORITY_DEFAULT, move |_, _, a| {
            log.lock().expect("the log").push(a.ent);
            gs_hooks::Status::Ignored
        });
    asked
}

/// CBot::IsPlayerLookingAtMe: a player whose view is no number looks at nobody, and its eyes are
/// not asked for.
#[test]
fn a_view_that_is_no_number_looks_at_no_bot() {
    let mut server = Server::start(None, &[]);
    server.human(1, "1");
    server.eng.ent_mut(1).expect("the player").v_angle = [f32::NAN; 3];
    let asked = eyes_asked(&mut server);
    let senses = bot_senses(2);
    let world = server.world();
    let smokes = &world.state.bots.smokes;
    let looks =
        super::sight::is_looking_at_me(world.actors.hooks, world.eng, smokes, (5, &senses), 1);
    assert!(!looks);
    assert_eq!(*asked.lock().expect("the log"), Vec::<u16>::new());
}

/// UTIL_IsVisibleToTeam, asks for the eyes of an enemy as it traces from them: where no spot is to
/// be hidden at, nobody is asked.
#[test]
fn a_retreat_with_no_spot_asks_for_no_eyes() {
    let files: [(&str, &[u8]); 1] = [("maps/test.nav", &mesh("tspawn", "ctspawn"))];
    let mut server = Server::start_with(None, &[("mp_autoteambalance", "0")], &files);
    server.human(1, "1");
    let asked = eyes_asked(&mut server);
    let senses = bot_senses(2);
    let mut world = server.world();
    let start = world.state.bots.map.nav.areas().next().expect("an area").0;
    let spot = super::tasks::retreat_spot(&mut world, (5, &senses), start, 500.0);
    assert_eq!(spot, None);
    assert_eq!(*asked.lock().expect("the log"), Vec::<u16>::new());
}
