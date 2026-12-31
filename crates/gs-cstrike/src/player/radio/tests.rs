//! Tests of the radio through the client commands.

use gs_hooks::surface::{EngineApi, GameDll, MsgDest};

use crate::double::Double;
use crate::hostage::tests::{join, started, CT, T};
use crate::player::usermsg::{self, Msg};
use crate::player::{
    Menu, DEAD_DEAD, FL_CLIENT, FL_SPECTATOR, OBS_CHASE_FREE, OBS_CHASE_LOCKED, OBS_IN_EYE,
    OBS_ROAMING,
};
use crate::{Game, FL_DORMANT};

const CT_2: u16 = 3;

/// Each menu: its command, its text, its keys, and its lines as alias, sentence and text.
type Menus = [(
    &'static str,
    &'static str,
    u16,
    &'static [(&'static str, &'static str, &'static str)],
); 3];
const MENUS: Menus = [
    (
        "radio1",
        "#RadioA",
        0x23f,
        &[
            ("coverme", "%!MRAD_COVERME", "#Cover_me"),
            ("takepoint", "%!MRAD_TAKEPOINT", "#You_take_the_point"),
            ("holdpos", "%!MRAD_POSITION", "#Hold_this_position"),
            ("regroup", "%!MRAD_REGROUP", "#Regroup_team"),
            ("followme", "%!MRAD_FOLLOWME", "#Follow_me"),
            ("takingfire", "%!MRAD_HITASSIST", "#Taking_fire"),
        ],
    ),
    (
        "radio2",
        "#RadioB",
        0x23f,
        &[
            ("go", "%!MRAD_GO", "#Go_go_go"),
            ("fallback", "%!MRAD_FALLBACK", "#Team_fall_back"),
            ("sticktog", "%!MRAD_STICKTOG", "#Stick_together_team"),
            ("getinpos", "%!MRAD_GETINPOS", "#Get_in_position_and_wait"),
            ("stormfront", "%!MRAD_STORMFRONT", "#Storm_the_front"),
            ("report", "%!MRAD_REPORTIN", "#Report_in_team"),
        ],
    ),
    (
        "radio3",
        "#RadioC",
        0x3ff,
        &[
            ("roger", "", ""),
            ("enemyspot", "%!MRAD_ENEMYSPOT", "#Enemy_spotted"),
            ("needbackup", "%!MRAD_BACKUP", "#Need_backup"),
            ("sectorclear", "%!MRAD_CLEAR", "#Sector_clear"),
            ("inposition", "%!MRAD_INPOS", "#In_position"),
            ("reportingin", "%!MRAD_REPRTINGIN", "#Reporting_in"),
            ("getout", "%!MRAD_BLOW", "#Get_out_of_there"),
            ("negative", "%!MRAD_NEGATIVE", "#Negative"),
            ("enemydown", "%!MRAD_ENEMYDOWN", "#Enemy_down"),
        ],
    ),
];

/// A round with the CTs 1 and 3 and a Terrorist. Player 1 may speak at once.
fn match_with(cvars: &[(&str, &str)]) -> (Game, Double) {
    let mut eng = Double::new(40);
    for (name, value) in cvars {
        eng.cvar_register(name, value, 0);
    }
    let mut game = Game::default();
    started(&mut game, &mut eng);
    join(&mut game, &mut eng, CT_2, "2");
    game.ids = usermsg::link(&mut eng);
    for ent in [CT, T, CT_2] {
        let v = eng.ent_mut(ent).unwrap();
        (v.deadflag, v.health, v.flags) = (0, 100.0, FL_CLIENT);
        game.players.get_mut(&ent).unwrap().radio_messages = 60;
    }
    game.players.get_mut(&CT).unwrap().netname = "Ann".to_string();
    eng.set_time(10.0);
    eng.sent.clear();
    (game, eng)
}

/// What `ent` sends with the commands.
fn sent(game: &mut Game, eng: &mut Double, ent: u16, cmds: &[&str]) -> Vec<(u16, u8, Vec<u8>)> {
    eng.sent.clear();
    for cmd in cmds {
        assert!(game.client_command(eng, ent, cmd), "{cmd}");
    }
    let sent = std::mem::take(&mut eng.sent).into_iter();
    sent.map(|(dest, kind, body)| match dest {
        MsgDest::One(ent) => (ent, kind, body),
        other => panic!("a message to {other:?}"),
    })
    .collect()
}

/// Who hears a "go" of the CT.
fn hearers(game: &mut Game, eng: &mut Double) -> Vec<u16> {
    let now = eng.now;
    eng.set_time(now + 2.0);
    let audio = game.ids.get(Msg::SendAudio);
    let sent = sent(game, eng, CT, &["go"]);
    let heard = sent.iter().filter(|(_, kind, _)| *kind == audio);
    heard.map(|(ent, _, _)| *ent).collect()
}

/// The sound, the text and the icon of a line that player 1 says, as `dest` gets them.
fn line(game: &Game, dest: u16, sentence: &str, verbose: &str) -> [(u16, u8, Vec<u8>); 3] {
    let audio = format!("\x01{sentence}\0\x64\0");
    let text = format!("\x051\0#Game_radio\0Ann\0{verbose}\0");
    // TE_PLAYERATTACHMENT, the speaker, 35 units up, the model, 1.5 seconds.
    let model = game.state.radio_model.to_le_bytes();
    let icon = [&[124, 1, 0x18, 1][..], &model, &[15, 0]].concat();
    [
        (dest, game.ids.get(Msg::SendAudio), audio.into_bytes()),
        (dest, game.ids.get(Msg::TextMsg), text.into_bytes()),
        (dest, 23, icon),
    ]
}

#[test]
fn every_slot_of_the_menus_and_its_alias_say_the_same_line_to_the_team() {
    let (mut game, mut eng) = match_with(&[]);
    for (command, title, keys, lines) in MENUS {
        let shown = [&keys.to_le_bytes()[..], b"\xff\0", title.as_bytes(), b"\0"].concat();
        let show_menu = game.ids.get(Msg::ShowMenu);
        for (i, &(alias, sentence, verbose)) in lines.iter().enumerate() {
            let pick = format!("menuselect {}", i + 1);
            for cmds in [&[command, &pick][..], &[alias]] {
                let now = eng.now;
                eng.set_time(now + 2.0);
                let expected = if alias == "roger" {
                    let sentences = [
                        ("%!MRAD_ROGER", "#Roger_that"),
                        ("%!MRAD_AFFIRM", "#Affirmative"),
                    ];
                    sentences[eng.random.clone().random_long(0, 1) as usize]
                } else {
                    (sentence, verbose)
                };
                let mut out = sent(&mut game, &mut eng, CT, cmds);
                if cmds.len() == 2 {
                    assert_eq!(out.remove(0), (CT, show_menu, shown.clone()));
                }
                let to = |ent| line(&game, ent, expected.0, expected.1);
                assert_eq!(out, [to(CT), to(CT_2)].concat(), "{cmds:?}");
            }
        }
    }
}

#[test]
fn slot_1_of_the_third_menu_is_roger_or_affirmative() {
    let (mut game, mut eng) = match_with(&[]);
    let mut said = [false; 2];
    for _ in 0..40 {
        let now = eng.now;
        eng.set_time(now + 2.0);
        let draws = eng.draws;
        let out = sent(&mut game, &mut eng, CT, &["roger"]);
        assert_eq!(eng.draws, draws + 1);
        said[usize::from(out[0].2.starts_with(b"\x01%!MRAD_AFFIRM\0"))] = true;
    }
    assert_eq!(said, [true; 2]);
}

/// The menu stays after a pick, and a slot without a line costs a message and the wait too.
#[test]
fn a_player_waits_after_a_message_and_has_a_limit_in_a_round() {
    let (mut game, mut eng) =
        match_with(&[("mp_radio_timeout", "3"), ("mp_radio_maxinround", "4")]);
    let radio = |game: &Game| {
        let player = &game.players[&CT];
        (player.radio_messages, player.radio_time)
    };
    game.players.get_mut(&CT).unwrap().radio_messages = 3;
    assert_eq!(
        sent(&mut game, &mut eng, CT, &["radio2", "menuselect 9"]).len(),
        1
    );
    assert_eq!(radio(&game), (2, 13.0));
    assert!(game.players[&CT].menu == Menu::Radio2);
    eng.set_time(13.0);
    assert!(sent(&mut game, &mut eng, CT, &["menuselect 1"]).is_empty());
    eng.set_time(13.1);
    assert_eq!(sent(&mut game, &mut eng, CT, &["menuselect 1"]).len(), 6);
    eng.set_time(20.0);
    assert_eq!(sent(&mut game, &mut eng, CT, &["go"]).len(), 6);
    eng.set_time(30.0);
    assert!(sent(&mut game, &mut eng, CT, &["go"]).is_empty());
    assert_eq!(radio(&game), (0, 23.0));

    sent(&mut game, &mut eng, CT, &["menuselect 10"]);
    assert!(game.players[&CT].menu == Menu::Off);
    let v = eng.ent_mut(CT).unwrap();
    v.deadflag = DEAD_DEAD as u8;
    let (state, actors) = game.split();
    let crate::actors::Actors {
        players,
        rules,
        ids,
        hooks,
    } = actors;
    crate::player::spawn::round_respawn(&mut eng, ids, CT, players, state, rules, hooks);
    assert_eq!(radio(&game), (4, 0.0));
}

#[test]
fn the_dead_open_no_menu_and_say_nothing() {
    let (mut game, mut eng) = match_with(&[]);
    let cmds = [
        "radio1",
        "radio2",
        "radio3",
        "coverme",
        "negative",
        "smartradio",
    ];
    eng.ent_mut(CT).unwrap().deadflag = DEAD_DEAD as u8;
    assert!(sent(&mut game, &mut eng, CT, &cmds).is_empty());
    assert_eq!(game.players[&CT].radio_messages, 60);

    // A menu that was open at the death still takes the message, which nobody hears.
    game.players.get_mut(&CT).unwrap().menu = Menu::Radio1;
    eng.ent_mut(CT).unwrap().deadflag = DEAD_DEAD as u8;
    assert!(sent(&mut game, &mut eng, CT, &["menuselect 1"]).is_empty());
    assert_eq!(game.players[&CT].radio_messages, 59);
}

#[test]
fn ignorerad_turns_the_radio_off_and_on_for_one_player() {
    let (mut game, mut eng) = match_with(&[]);
    let text_msg = game.ids.get(Msg::TextMsg);
    let told = sent(&mut game, &mut eng, CT_2, &["ignorerad"]);
    assert_eq!(told, [(CT_2, text_msg, b"\x04#Ignore_Radio\0".to_vec())]);
    assert_eq!(hearers(&mut game, &mut eng), [CT]);
    let told = sent(&mut game, &mut eng, CT_2, &["ignorerad"]);
    assert_eq!(told, [(CT_2, text_msg, b"\x04#Accept_Radio\0".to_vec())]);
    assert_eq!(hearers(&mut game, &mut eng), [CT, CT_2]);
}

#[test]
fn the_dead_of_the_team_hear_the_radio_and_a_dormant_player_does_not() {
    let (mut game, mut eng) = match_with(&[]);
    eng.ent_mut(CT_2).unwrap().deadflag = DEAD_DEAD as u8;
    assert_eq!(hearers(&mut game, &mut eng), [CT, CT_2]);
    eng.ent_mut(CT_2).unwrap().flags |= FL_DORMANT;
    assert_eq!(hearers(&mut game, &mut eng), [CT]);
}

#[test]
fn in_free_for_all_a_player_hears_only_its_own_radio() {
    let (mut game, mut eng) = match_with(&[("mp_freeforall", "1")]);
    assert_eq!(hearers(&mut game, &mut eng), [CT]);
}

#[test]
fn a_spectator_hears_the_team_of_the_player_it_follows() {
    let (mut game, mut eng) = match_with(&[]);
    eng.ent_mut(T).unwrap().flags |= FL_SPECTATOR;
    let mut hears = |mode, target| {
        eng.ent_mut(T).unwrap().iuser1 = mode;
        game.players.get_mut(&T).unwrap().observer_target = target;
        hearers(&mut game, &mut eng).contains(&T)
    };
    for mode in [OBS_CHASE_LOCKED, OBS_CHASE_FREE, OBS_IN_EYE] {
        assert!(hears(mode, Some(CT_2)));
        assert!(!hears(mode, Some(T)));
        assert!(!hears(mode, None));
    }
    assert!(!hears(OBS_ROAMING, Some(CT_2)));

    // And says nothing.
    game.players.get_mut(&T).unwrap().menu = Menu::Radio1;
    assert!(sent(&mut game, &mut eng, T, &["menuselect 1"]).is_empty());
}

#[test]
fn mp_show_radioicon_0_shows_no_icon() {
    let (mut game, mut eng) = match_with(&[("mp_show_radioicon", "0")]);
    let out = sent(&mut game, &mut eng, CT, &["go"]);
    let [audio, text, _] = line(&game, CT, "%!MRAD_GO", "#Go_go_go");
    assert_eq!(out[..2], [audio, text]);
    assert_eq!(out.len(), 4);
}

/// Spawn lets a player change its view, and it runs when a client connects.
#[test]
fn who_joins_the_spectators_first_can_choose_its_view() {
    let (mut game, mut eng) = match_with(&[]);
    game.client_put_in_server(&mut eng, 4);
    assert!(game.client_command(&mut eng, 4, "jointeam 6"));
    assert!(game.client_command(&mut eng, 4, "specmode 4"));
    assert_eq!(eng.ent(4).unwrap().iuser1, OBS_IN_EYE);
}
