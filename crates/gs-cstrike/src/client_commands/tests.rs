//! Tests of the small player commands and the map votes, through the client commands.

use gs_hooks::surface::{CvarRef, EngineApi, GameDll, MsgDest};

use crate::double::Double;
use crate::hostage::tests::{join, started, CT, T};
use crate::player::hud::{HUD_PRINTCENTER, HUD_PRINTCONSOLE, HUD_PRINTTALK};
use crate::player::usermsg::Msg;
use crate::player::{DEAD_DEAD, OBS_IN_EYE, OBS_ROAMING};
use crate::weapons::WeaponId;
use crate::Game;

/// A round with a CT and a Terrorist, and nothing sent yet.
fn started_game(cvars: &[(&str, &str)]) -> (Game, Double) {
    let mut eng = Double::new(64);
    let mut game = Game::default();
    for (name, value) in cvars {
        eng.cvar_register(name, value, 0);
    }
    started(&mut game, &mut eng);
    (game, eng)
}

/// Client `ent` types `cmd` at `now`. The messages of one kind that go out: whom for, and the
/// body.
fn typed(
    game: &mut Game,
    eng: &mut Double,
    now: f32,
    ent: u16,
    cmd: &str,
    kind: Msg,
) -> Vec<(MsgDest, Vec<u8>)> {
    eng.set_time(now);
    eng.sent.clear();
    game.client_command(eng, ent, cmd);
    let kind = game.ids.get(kind);
    let sent = eng.sent.iter().filter(|message| message.1 == kind);
    sent.map(|(dest, _, body)| (*dest, body.clone())).collect()
}

/// The TextMsg lines that `cmd` gives, each as its strings with a space between. All of them
/// have to go to `ent` and the place `dest`.
fn lines(
    game: &mut Game,
    eng: &mut Double,
    now: f32,
    ent: u16,
    cmd: &str,
    dest: u8,
) -> Vec<String> {
    let sent = typed(game, eng, now, ent, cmd, Msg::TextMsg);
    let line = |(to, body): (MsgDest, Vec<u8>)| {
        assert_eq!((to, body[0]), (MsgDest::One(ent), dest), "{cmd}");
        let strings = body[1..].split(|&b| b == 0).map(String::from_utf8_lossy);
        let strings: Vec<_> = strings.collect();
        strings.join(" ").trim_end_matches(' ').to_string()
    };
    sent.into_iter().map(line).collect()
}

#[test]
fn timeleft_tells_the_time_once_a_second() {
    let (mut game, mut eng) = started_game(&[]);
    let mut ask = |now, limit| {
        eng.cvar_set_string(CvarRef::Name("mp_timelimit"), limit);
        eng.set_time(now);
        game.start_frame(&mut eng);
        lines(&mut game, &mut eng, now, CT, "timeleft", HUD_PRINTTALK)
    };
    assert_eq!(ask(10.0, "0"), ["#Game_no_timelimit"]);
    assert!(ask(10.5, "0").is_empty(), "twice in a second");
    // The match began at 4.0: 20 minutes from then, less 35.5 s and cut to a whole second.
    assert_eq!(ask(39.5, "20"), ["#Game_timelimit 19 24"]);
    // 1143.999996 s, which a float rounds up to 1144.
    assert_eq!(ask(60.000_004, "20"), ["#Game_timelimit 19 03"]);
    assert_eq!(ask(1200.0, "20"), ["#Game_timelimit 0 04"]);
}

#[test]
fn ignoremsg_turns_off_first_the_enemies_and_then_everyone() {
    let (mut game, mut eng) = started_game(&[]);
    join(&mut game, &mut eng, 5, "2");
    let hears = |game: &mut Game, eng: &mut Double, now, from| {
        let sent = typed(game, eng, now, from, "say hi", Msg::SayText);
        sent.iter().any(|(to, _)| *to == MsgDest::One(CT))
    };
    let mut toggle = |now, text| {
        assert_eq!(
            lines(&mut game, &mut eng, now, CT, "ignoremsg", HUD_PRINTCENTER),
            [text]
        );
        let team = hears(&mut game, &mut eng, now + 1.0, 5);
        (team, hears(&mut game, &mut eng, now + 1.0, T))
    };
    assert_eq!(toggle(10.0, "#Ignore_Broadcast_Messages"), (true, false));
    assert_eq!(
        toggle(20.0, "#Ignore_Broadcast_Team_Messages"),
        (false, false)
    );
    assert_eq!(toggle(30.0, "#Accept_All_Messages"), (true, true));
}

#[test]
fn fullupdate_sends_the_hud_again_after_six_tenths_of_a_second() {
    let (mut game, mut eng) = started_game(&[]);
    let mut ask = |now| typed(&mut game, &mut eng, now, CT, "fullupdate", Msg::ResetHUD).len();
    assert_eq!([ask(10.0), ask(10.5), ask(10.7)], [1, 0, 1]);
}

#[test]
fn nightvision_goes_on_and_off_for_the_player_and_its_observer() {
    let (mut game, mut eng) = started_game(&[]);
    let ask = |game: &mut Game, eng: &mut Double, now| {
        typed(game, eng, now, CT, "nightvision", Msg::NVGToggle)
    };
    assert!(ask(&mut game, &mut eng, 10.0).is_empty(), "no goggles");

    game.players.get_mut(&CT).expect("a player").has_nightvision = true;
    let watcher = eng.ent_mut(T).expect("a player");
    watcher.iuser1 = OBS_IN_EYE;
    watcher.iuser2 = i32::from(CT);
    let both = |on| vec![(MsgDest::One(CT), vec![on]), (MsgDest::One(T), vec![on])];
    eng.sounds.clear();
    assert!(ask(&mut game, &mut eng, 10.2).is_empty(), "too soon");
    let draws = eng.draws;
    assert_eq!(ask(&mut game, &mut eng, 10.4), both(1));
    assert_eq!(ask(&mut game, &mut eng, 11.0), both(0));
    assert_eq!(eng.draws - draws, 4, "a volume for each sound");
    let sounds: Vec<_> = eng.sounds.iter().map(|s| (s.0, s.2.as_str())).collect();
    let (on, off) = ("items/nvg_on.wav", "items/nvg_off.wav");
    assert_eq!(sounds, [(CT, on), (T, on), (CT, off), (T, off)]);

    eng.ent_mut(CT).expect("a player").deadflag = DEAD_DEAD as u8;
    assert!(ask(&mut game, &mut eng, 12.0).is_empty(), "dead");
}

#[test]
fn give_needs_sv_cheats_and_the_name_of_a_weapon() {
    let (mut game, mut eng) = started_game(&[("sv_cheats", "0")]);
    let has = |game: &Game, id| {
        let weapons = (0..64).filter_map(|ent| game.state.weapons.get(ent));
        weapons.into_iter().any(|weapon| weapon.id == id)
    };
    game.client_command(&mut eng, CT, "give weapon_ak47");
    assert!(!has(&game, WeaponId::Ak47), "no cheats");
    eng.cvar_set_string(CvarRef::Name("sv_cheats"), "1");
    for name in [
        "airbox",
        "item_kevlar",
        "weapon_c4",
        "weapon_nothing",
        "AK47",
    ] {
        game.client_command(&mut eng, CT, &format!("give {name}"));
    }
    assert!(!has(&game, WeaponId::Ak47) && !has(&game, WeaponId::C4));
    game.client_command(&mut eng, CT, "give weapon_AK47");
    assert!(has(&game, WeaponId::Ak47));
    let slot = game.state.registry.ammo_index(Some("762Nato")) as usize;
    assert_eq!(game.players[&CT].ammo[slot], 90);
}

#[test]
fn mp_debug_shows_and_sets_its_flags_for_a_developer() {
    let (mut game, mut eng) = started_game(&[("developer", "0")]);
    let mut ask = |cmd: &str| {
        eng.prints.clear();
        game.client_command(&mut eng, CT, cmd);
        eng.prints.concat()
    };
    assert_eq!(ask("mp_debug +bot"), "");
    eng.cvar_set_string(CvarRef::Name("developer"), "1");
    let mut ask = |cmd: &str| {
        eng.prints.clear();
        game.client_command(&mut eng, CT, cmd);
        eng.prints.concat()
    };
    assert_eq!(ask("mp_debug +bot"), "mp_debug: bot is now on\n");
    assert_eq!(ask("mp_debug tutor"), "mp_debug: tutor is off\n");
    assert_eq!(ask("mp_debug -no"), "mp_debug: unknown variable 'no'\n");
    assert_eq!(
        ask("mp_debug"),
        "mp_debug:\n  bot: on\n  career: off\n  tutor: off\n  stats: off\n  hostage: off\n  all: on\n"
    );
    assert_eq!(ask("mp_debug -all"), "mp_debug: all is now off\n");
    assert_eq!(ask("mp_debug bot"), "mp_debug: bot is off\n");
}

/// A cycle of two maps on the second of them, with the five seconds of votemap behind.
fn voting(cvars: &[(&str, &str)]) -> (Game, Double) {
    let (mut game, mut eng) = started_game(&[
        ("mapcyclefile", "mapcycle.txt"),
        ("mp_limitteams", "0"),
        ("mp_timelimit", "20"),
    ]);
    eng.files.insert(
        "mapcycle.txt".into(),
        b"de_dust\nde_none\ncs_office\n".to_vec(),
    );
    eng.valid_maps = vec!["de_dust".into(), "cs_office".into()];
    eng.map = "cs_office".into();
    for ent in [2, 3] {
        join(&mut game, &mut eng, ent, "2");
    }
    for (name, value) in cvars {
        eng.cvar_set_string(CvarRef::Name(name), value);
    }
    (game, eng)
}

#[test]
fn votemap_refuses_what_is_no_vote() {
    let (mut game, mut eng) = voting(&[]);
    let mut ask = |now, ent, cmd| lines(&mut game, &mut eng, now, ent, cmd, HUD_PRINTCONSOLE);
    let usage = [
        "#Votes 1 de_dust 0",
        "#Votes 2 cs_office 0",
        "#Game_votemap_usage",
    ];
    assert_eq!(ask(100.0, CT, "votemap 1"), ["#Cannot_Vote_Map"]);
    assert_eq!(ask(101.0, CT, "votemap 1"), ["#Wait_3_Seconds"]);
    assert_eq!(ask(101.2, CT, "votemap 1"), [""; 0]);
    let wrong = [
        "votemap",
        "votemap 0",
        "votemap 3",
        "votemap 1 2",
        "votemap 000001",
    ];
    for (n, cmd) in wrong.iter().enumerate() {
        assert_eq!(ask(200.0 + 4.0 * n as f32, CT, cmd), usage, "{cmd}");
    }
    assert_eq!(
        ask(300.0, T, "votemap 1"),
        ["#Cannot_Vote_Need_More_People"],
        "a team of one"
    );
    assert_eq!(ask(400.0, CT, "listmaps"), usage[..2]);
    assert_eq!(ask(400.2, CT, "listmaps"), [""; 0]);
}

#[test]
fn votemap_is_not_available_without_the_m_of_mp_vote_flags() {
    let (mut game, mut eng) = voting(&[("mp_vote_flags", "k")]);
    assert_eq!(
        lines(&mut game, &mut eng, 200.0, CT, "votemap 1", HUD_PRINTCENTER),
        ["#Command_Not_Available"]
    );
}

#[test]
fn a_map_vote_counts_changes_leaves_and_passes() {
    let (mut game, mut eng) = voting(&[]);
    // Four players with mp_mapvoteratio 0.66: int(4 * 0.66 + 0.5) = 3 votes.
    let ask = |game: &mut Game, eng: &mut Double, now, ent, cmd| {
        lines(game, eng, now, ent, cmd, HUD_PRINTCONSOLE)
    };
    let votes = |n, first: &str, second: &str| {
        vec![
            format!("#Game_voted_for_map {n}"),
            first.to_string(),
            second.to_string(),
            "#Game_required_votes 3".to_string(),
        ]
    };
    assert_eq!(
        ask(&mut game, &mut eng, 200.0, CT, "votemap 2abc"),
        votes(2, "#Votes 1 de_dust 0", "#Vote 2 cs_office 1")
    );
    assert_eq!(
        ask(&mut game, &mut eng, 204.0, CT, "votemap 1"),
        votes(1, "#Vote 1 de_dust 1", "#Votes 2 cs_office 0")
    );
    assert_eq!(
        ask(&mut game, &mut eng, 204.0, 2, "votemap 1"),
        votes(1, "#Votes 1 de_dust 2", "#Votes 2 cs_office 0")
    );
    game.client_disconnect(&mut eng, 2);
    assert_eq!(
        ask(&mut game, &mut eng, 206.0, CT, "listmaps")[0],
        "#Vote 1 de_dust 1"
    );
    join(&mut game, &mut eng, 2, "2");
    ask(&mut game, &mut eng, 210.0, 2, "votemap 1");
    assert!(eng.level_changes.is_empty());
    ask(&mut game, &mut eng, 210.0, 3, "votemap 1");
    assert_eq!(eng.level_changes, [("de_dust".to_string(), None)]);
}

/// The map that is on gets 30 minutes more, and the votes start again.
#[test]
fn a_vote_for_the_map_that_is_on_extends_it() {
    let (mut game, mut eng) = voting(&[("mp_mapvoteratio", "0.1")]);
    eng.set_time(200.0);
    game.client_command(&mut eng, CT, "votemap 2");
    let ratio = eng.cvar_get_string(CvarRef::Name("mp_mapvoteratio"));
    assert_eq!(ratio, "0.35");
    assert_eq!(eng.cvar_get_float(CvarRef::Name("mp_timelimit")), 50.0);
    let last = eng.sent.last().expect("a message");
    assert_eq!(last.0, MsgDest::All);
    assert_eq!(last.2, b"\x04#Map_Vote_Extend\0");
    assert!(eng.level_changes.is_empty());
    assert_eq!(
        lines(&mut game, &mut eng, 210.0, CT, "listmaps", HUD_PRINTCONSOLE)[1],
        "#Votes 2 cs_office 0"
    );
}

#[test]
fn the_number_of_an_observer_command_is_read_like_atoi() {
    let (mut game, mut eng) = started_game(&[]);
    game.client_command(&mut eng, CT, "specmode \"3abc\"");
    assert_eq!(game.players[&CT].observer_last_mode, OBS_ROAMING);
    game.client_command(&mut eng, CT, "specmode abc");
    assert_eq!(game.players[&CT].observer_last_mode, 0);
}

/// The name is cut to 126 bytes, also inside a character.
#[test]
fn an_unknown_command_is_told_to_the_living() {
    let (mut game, mut eng) = started_game(&[]);
    let name = format!("a{}", "\u{e9}".repeat(80));
    let sent = typed(&mut game, &mut eng, 10.0, CT, &name, Msg::TextMsg);
    let mut body = b"\x02#Game_unknown_command\0".to_vec();
    body.extend_from_slice(&name.as_bytes()[..126]);
    body.extend_from_slice(b"\n\0");
    assert_eq!(sent, [(MsgDest::One(CT), body)]);
    for known in ["fov 20", "vban 1", "nightvision"] {
        let sent = typed(&mut game, &mut eng, 10.0, CT, known, Msg::TextMsg);
        assert!(sent.is_empty(), "{known}");
    }
}
