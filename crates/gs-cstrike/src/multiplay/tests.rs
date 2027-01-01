//! The round clock on the test engine: the timings of an empty server and of a bomb map,
//! the messages of a round end, and the cvars the game registers.

use gs_hooks::surface::{fcvar, AlertType, CvarRef, EngineApi, EventArgs, GameDll, MsgDest};

use super::{Rules, WinStatus};
use crate::consts::{IN_ATTACK, SVC_INTERMISSION};
use crate::double::Double;
use crate::kind::Kind;
use crate::player::hud::{HUD_PRINTCENTER, HUD_PRINTCONSOLE, HUD_PRINTNOTIFY};
use crate::player::signals::SIGNAL_BOMB;
use crate::player::{
    ArmorType, ModelName, Msg, Player, Team, DEAD_DEAD, DEAD_NO, DEAD_RESPAWNABLE, FL_PROXY,
    FL_SPECTATOR,
};
use crate::weapons::c4::BOMB_FLAG_DROPPED;
use crate::Game;

/// The flags of the game cvars: FCVAR_SERVER.
const S: u32 = fcvar::SERVER;

/// A worldspawn-less server with `classnames` spawned before `server_activate`, so the map
/// conditions see them. The clock starts at `t`.
fn server(classnames: &[&str], cvars: &[(&str, &str)], t: f32) -> (Game, Double) {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    for (name, value) in cvars {
        eng.cvar_register(name, value, 0);
    }
    eng.set_time(t);
    for (i, class) in classnames.iter().enumerate() {
        let ent = 2 + i as u16;
        // The engine names the edict before the game spawns it; the Double does not.
        if let Some(v) = eng.ent_mut(ent) {
            v.classname = class.to_string();
        }
        game.key_value(&mut eng, ent, "classname", class);
        if class.starts_with("info_player_") {
            // A spawn spot records only with an origin (factory.rs), and TeamFull counts them.
            game.key_value(&mut eng, ent, "origin", "64 64 64");
        }
        game.spawn(&mut eng, ent);
    }
    // A map has spots for each team, so the teams are not full from the start: four deathmatch
    // spots for the terrorists and four starts for the CTs, after the listed entities.
    for n in 0..8 {
        let class = if n < 4 {
            "info_player_deathmatch"
        } else {
            "info_player_start"
        };
        let ent = 8 + n;
        if let Some(v) = eng.ent_mut(ent) {
            v.classname = class.to_string();
        }
        game.key_value(&mut eng, ent, "classname", class);
        game.key_value(&mut eng, ent, "origin", "64 64 64");
        game.spawn(&mut eng, ent);
    }
    game.game_init(&mut eng);
    game.server_activate(&mut eng, 8);
    (game, eng)
}

/// A TeamScore body: the team name, then the wins as a short.
fn team_score(name: &str, wins: i16) -> Vec<u8> {
    let mut body = name.as_bytes().to_vec();
    body.push(0);
    body.extend_from_slice(&wins.to_le_bytes());
    body
}

/// Runs a Think at time `t` and returns what it sent.
fn frame(game: &mut Game, eng: &mut Double, t: f32) -> Vec<(MsgDest, u8, Vec<u8>)> {
    eng.set_time(t);
    eng.sent.clear();
    game.start_frame(eng);
    eng.sent.clone()
}

/// The sent messages of one kind, by the id `Ids` gave it.
fn of_kind(game: &Game, sent: &[(MsgDest, u8, Vec<u8>)], msg: Msg) -> Vec<Vec<u8>> {
    let kind = game.ids.get(msg);
    sent.iter()
        .filter(|(_, k, _)| *k == kind)
        .map(|(_, _, body)| body.clone())
        .collect()
}

/// A TextMsg body: the destination byte, then the null-terminated strings.
fn text(dest: u8, strings: &[&str]) -> Vec<u8> {
    let mut body = vec![dest];
    for s in strings {
        body.extend_from_slice(s.as_bytes());
        body.push(0);
    }
    body
}

/// The round clock of an empty server: the first freeze is 8 s (6 + 2), the round is 300 s,
/// and each time-out round end pushes the round time 60 s on without a message, so the
/// timer reads 360 s at each one. RestartRound never runs. The original: CHalfLifeMultiplay::Think.
#[test]
fn an_empty_non_objective_map_keeps_a_360_second_round_clock() {
    let (mut game, mut eng) = server(&[], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    assert_eq!(
        game.rules.round_start_time, 1.0,
        "the first Think sets the start (mp:2409)"
    );

    frame(&mut game, &mut eng, 8.99);
    assert!(game.rules.freeze_period, "the freeze lasts to 9.0");

    let sent = frame(&mut game, &mut eng, 9.0);
    assert!(!game.rules.freeze_period, "the freeze ends at 9.0");
    assert_eq!(game.rules.remaining(9.0), 300.0);
    assert_eq!(
        of_kind(&game, &sent, Msg::RoundTime),
        Vec::<Vec<u8>>::new(),
        "the round time is sent to each player, and there is none"
    );

    let sent = frame(&mut game, &mut eng, 309.0);
    assert!(
        sent.is_empty(),
        "a time-out round end with no objective sends nothing"
    );
    assert_eq!(game.rules.remaining(309.0), 360.0);

    let sent = frame(&mut game, &mut eng, 669.0);
    assert!(sent.is_empty());
    assert_eq!(game.rules.remaining(669.0), 360.0);
}

/// The round end of a bomb map at 309.0 sends the four messages of Target_Saved in order, then the
/// restart at 314.0 locks the bomb messages and the 6 s freeze has no +2. The second
/// round ends at 620.0 with CT wins 2.
#[test]
fn a_bomb_map_round_ends_as_target_saved_and_restarts_after_five_seconds() {
    let (mut game, mut eng) = server(&["func_bomb_target"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    frame(&mut game, &mut eng, 9.0);

    let sent = frame(&mut game, &mut eng, 309.0);
    let all: Vec<(u8, Vec<u8>)> = sent.iter().map(|(_, k, b)| (*k, b.clone())).collect();
    let audio = [&[0u8][..], b"%!MRAD_ctwin\0", &100i16.to_le_bytes()].concat();
    let expect = [
        (game.ids.get(Msg::SendAudio), audio),
        (game.ids.get(Msg::TeamScore), team_score("CT", 1)),
        (game.ids.get(Msg::TeamScore), team_score("TERRORIST", 0)),
        (game.ids.get(Msg::TextMsg), text(4, &["#Target_Saved"])),
    ];
    assert_eq!(
        all,
        expect.to_vec(),
        "Broadcast ctwin, the TeamScores, then TextMsg"
    );
    assert_eq!(sent[0].0, MsgDest::Broadcast);
    assert_eq!(sent[3].0, MsgDest::All);

    assert!(frame(&mut game, &mut eng, 313.99).is_empty());
    assert_eq!(game.rules.remaining(309.0), 360.0);

    let sent = frame(&mut game, &mut eng, 314.0);
    assert_eq!(
        of_kind(&game, &sent, Msg::BombPickup),
        vec![Vec::<u8>::new()]
    );
    assert_eq!(
        of_kind(&game, &sent, Msg::ShowTimer),
        vec![Vec::<u8>::new()]
    );
    assert!(game.rules.freeze_period, "the freeze is on again");
    assert_eq!(
        game.rules.remaining(314.0),
        6.0,
        "mp_freezetime without the +2"
    );

    frame(&mut game, &mut eng, 320.0);
    assert!(!game.rules.freeze_period, "the 6 s freeze ends at 320.0");

    let sent = frame(&mut game, &mut eng, 620.0);
    assert_eq!(
        of_kind(&game, &sent, Msg::TeamScore),
        vec![team_score("CT", 2), team_score("TERRORIST", 0)],
        "the second Target_Saved, CT wins 2",
    );
}

/// A client that joins during the restart delay gets a round time of 0: the round is over by its
/// real start (SyncRoundTimer). The freeze end at 320.0 gives every player 300.
#[test]
fn a_joined_client_gets_the_round_time_at_the_freeze_end_and_at_init_hud() {
    let (mut game, mut eng) = server(&["func_bomb_target"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    frame(&mut game, &mut eng, 9.0);
    frame(&mut game, &mut eng, 309.0);

    // The client joins during the restart delay, at 311.0.
    eng.set_time(311.0);
    eng.sent.clear();
    game.key_value(&mut eng, 4, "classname", "info_player_start");
    game.spawn(&mut eng, 4);
    game.client_put_in_server(&mut eng, 1);
    game.player_pre_think(&mut eng, 1);
    game.player_pre_think(&mut eng, 1);
    eng.sent.clear();
    assert!(game.client_command(&mut eng, 1, "jointeam 2"));
    assert!(game.client_command(&mut eng, 1, "joinclass 1"));
    game.player_pre_think(&mut eng, 1);
    game.player_pre_think(&mut eng, 1);
    // Spawn and InitHUD both call SyncRoundTimer.
    let at_311 = of_kind(&game, &eng.sent, Msg::RoundTime);
    assert_eq!(
        at_311,
        vec![vec![0, 0], vec![0, 0]],
        "nothing left of the round at 311.0, from Spawn and from InitHUD"
    );

    frame(&mut game, &mut eng, 314.0);
    let sent = frame(&mut game, &mut eng, 320.0);
    let round_time = game.ids.get(Msg::RoundTime);
    assert!(
        sent.iter()
            .any(|(d, k, b)| *k == round_time && *d == MsgDest::One(1) && b == &[0x2c, 0x01]),
        "the freeze end sends 300 to the joined client: {sent:?}",
    );
}

/// ForceCam goes out once when a camera cvar changes, and AllowSpec once when
/// allow_spectators does.
#[test]
fn force_cam_and_allow_spec_are_sent_on_change_only() {
    let (mut game, mut eng) = server(&[], &[], 1.0);
    let sent = frame(&mut game, &mut eng, 1.0);
    assert_eq!(of_kind(&game, &sent, Msg::ForceCam), vec![vec![0, 0, 0]]);
    assert!(frame(&mut game, &mut eng, 1.5).is_empty());

    eng.cvar_set_float(CvarRef::Name("mp_forcecamera"), 1.0);
    let sent = frame(&mut game, &mut eng, 2.0);
    assert_eq!(of_kind(&game, &sent, Msg::ForceCam), vec![vec![1, 0, 0]]);
    assert!(
        frame(&mut game, &mut eng, 3.0).is_empty(),
        "no second ForceCam"
    );

    eng.cvar_set_float(CvarRef::Name("allow_spectators"), 0.0);
    let sent = frame(&mut game, &mut eng, 4.0);
    assert_eq!(of_kind(&game, &sent, Msg::AllowSpec), vec![vec![0]]);
    assert!(frame(&mut game, &mut eng, 5.0).is_empty());
    // A new map's rules keep the last camera values (the original never sets them, and the new
    // object reuses the freed one), so only a changed cvar sends ForceCam.
    game.server_activate(&mut eng, 8);
    let sent = frame(&mut game, &mut eng, 6.0);
    assert!(of_kind(&game, &sent, Msg::ForceCam).is_empty(), "{sent:?}");
    eng.cvar_set_float(CvarRef::Name("mp_fadetoblack"), 1.0);
    game.server_activate(&mut eng, 8);
    let sent = frame(&mut game, &mut eng, 7.0);
    assert_eq!(of_kind(&game, &sent, Msg::ForceCam), vec![vec![1, 0, 1]]);
}

/// The loser bonus of RestartRound: five CT wins pay the Terrorists 1400, 1900, 2400, 2900 and
/// 3400, then a Terrorist win pays the CTs 1500 and starts the bonus over.
#[test]
fn the_loser_bonus_grows_with_a_streak_and_resets_when_it_ends() {
    let mut rules = Rules::default();
    let mut paid = Vec::new();
    for _ in 0..5 {
        let before = rules.account_t;
        rules.win_status = WinStatus::Cts;
        rules.round_bonus(0);
        paid.push(rules.account_t - before);
    }
    let before = rules.account_ct;
    rules.win_status = WinStatus::Terrorists;
    rules.round_bonus(0);
    paid.push(rules.account_ct - before);
    assert_eq!(paid, vec![1400, 1900, 2400, 2900, 3400, 1500]);
}

/// Target_Saved pays the CTs 3250, and the restart gives the CT its account as a Money with the
/// track byte.
#[test]
fn the_bomb_round_pays_the_ct_at_the_restart() {
    let (mut game, mut eng) = server(&["func_bomb_target"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    eng.set_time(1.0);
    game.key_value(&mut eng, 4, "classname", "info_player_start");
    game.spawn(&mut eng, 4);
    game.client_put_in_server(&mut eng, 1);
    game.player_pre_think(&mut eng, 1);
    game.player_pre_think(&mut eng, 1);
    assert!(game.client_command(&mut eng, 1, "jointeam 2"));
    assert!(game.client_command(&mut eng, 1, "joinclass 1"));
    game.player_pre_think(&mut eng, 1);
    frame(&mut game, &mut eng, 9.0);
    frame(&mut game, &mut eng, 309.0);
    let sent = frame(&mut game, &mut eng, 314.0);
    let money = game.ids.get(Msg::Money);
    // 800 + 3250 = 4050, the track byte set.
    assert!(
        sent.iter()
            .any(|(d, k, b)| *k == money && *d == MsgDest::One(1) && b == &[0xd2, 0x0f, 0, 0, 1]),
        "the CT gets 4050 at the restart: {sent:?}",
    );
    assert_eq!(game.rules.account_ct, 0, "the CTs' team money is paid out");
}

/// sv_restart and sv_restartround announce the restart in the centre and the console, with the unit
/// of the delay, then clear the cvar. The delay is at most 60 s.
#[test]
fn sv_restart_announces_the_delay_and_clears_the_cvar() {
    let (mut game, mut eng) = server(&[], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    eng.cvar_set_float(CvarRef::Name("sv_restart"), 1.0);
    // The periodic think runs once a second, so the cvar is read at 2.5.
    let sent = frame(&mut game, &mut eng, 2.5);
    let text_kind = game.ids.get(Msg::TextMsg);
    let centre = text(HUD_PRINTCENTER, &["#Game_will_restart_in", "1", "SECOND"]);
    let console = text(
        HUD_PRINTCONSOLE,
        &["#Game_will_restart_in_console", "1", "SECOND"],
    );
    let bodies: Vec<_> = sent
        .iter()
        .filter(|(_, k, _)| *k == text_kind)
        .map(|(_, _, b)| b.clone())
        .collect();
    assert_eq!(bodies, vec![centre, console]);
    assert_eq!(eng.cvar_get_float(CvarRef::Name("sv_restart")), 0.0);

    eng.cvar_set_float(CvarRef::Name("sv_restart"), 100.0);
    let sent = frame(&mut game, &mut eng, 3.6);
    let console = text(
        HUD_PRINTCONSOLE,
        &["#Game_will_restart_in_console", "100", "SECONDS"],
    );
    assert!(
        sent.iter()
            .any(|(_, k, b)| *k == text_kind && b == &console),
        "a long delay is kept: {sent:?}",
    );
}

/// A freeze end gives the joined living players their speed and the shot.
#[test]
fn the_freeze_end_gives_the_joined_player_the_knife_speed_and_the_shot() {
    let (mut game, mut eng) = server(&["func_bomb_target"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    game.key_value(&mut eng, 4, "classname", "info_player_start");
    game.spawn(&mut eng, 4);
    game.client_put_in_server(&mut eng, 1);
    game.player_pre_think(&mut eng, 1);
    game.player_pre_think(&mut eng, 1);
    assert!(game.client_command(&mut eng, 1, "jointeam 2"));
    assert!(game.client_command(&mut eng, 1, "joinclass 1"));
    game.player_pre_think(&mut eng, 1);
    assert_eq!(eng.ent(1).expect("client 1").maxspeed, 1.0, "frozen");
    frame(&mut game, &mut eng, 9.0);
    assert!(!game.rules.freeze_period);
    assert_eq!(
        eng.ent(1).expect("client 1").maxspeed,
        250.0,
        "the knife speed"
    );
    assert!(game.players.get(&1).is_some_and(|p| p.can_shoot));
    // The CT's USP was deployed at the spawn, which sets the one-handed animation extension.
    assert_eq!(
        game.players.get(&1).map(|p| p.anim.anim_ext),
        Some("onehanded")
    );
}

/// AddAccount caps the account at 16000 and sends it with the track byte; CheckStartMoney clamps
/// mp_startmoney.
#[test]
fn the_account_and_the_start_money_are_clamped() {
    let (game, mut eng) = server(&[], &[("mp_startmoney", "20000")], 1.0);
    let mut player = Player {
        account: 15000,
        ..Player::default()
    };
    crate::player::money::add_account(
        &mut player,
        &mut eng,
        &game.ids,
        1,
        3250,
        crate::player::money::RewardType::None,
        true,
        &Default::default(),
    );
    assert_eq!(player.account, 16000);
    let money = game.ids.get(Msg::Money);
    assert_eq!(
        eng.sent.last().map(|(d, k, b)| (*d, *k, b.clone())),
        Some((MsgDest::One(1), money, vec![0x80, 0x3e, 0, 0, 1])),
    );

    crate::player::money::check_start_money(&mut eng);
    assert_eq!(eng.cvar_get_float(CvarRef::Name("mp_startmoney")), 16000.0);
}

/// The rest of the round money: the streak of the CTs counts the same way, only the end of a streak
/// of two starts the bonus over, the hostages pay the winner, each rescued one pays the CTs, and
/// the Terrorists of an escape map get no bonus.
#[test]
fn the_round_money_follows_both_streaks_the_hostages_and_the_map() {
    let round = |rules: &mut Rules, winner: WinStatus, hostages: i32| {
        (rules.account_t, rules.account_ct) = (0, 0);
        rules.win_status = winner;
        rules.round_bonus(hostages);
        (rules.account_t, rules.account_ct)
    };
    let mut rules = Rules::default();
    // One lost round is no streak, so it neither adds to the bonus nor starts it over.
    assert_eq!(round(&mut rules, WinStatus::Cts, 0), (1400, 0));
    assert_eq!(round(&mut rules, WinStatus::Terrorists, 300), (300, 1400));
    assert_eq!(round(&mut rules, WinStatus::Cts, 300), (1400, 300));
    for lost in [1400, 1900, 2400, 2900, 3400, 3400] {
        assert_eq!(round(&mut rules, WinStatus::Terrorists, 0), (0, lost));
    }
    // A draw leaves the streak, and its bonus has no more to grow.
    assert_eq!(round(&mut rules, WinStatus::Draw, 300), (0, 0));
    assert_eq!(round(&mut rules, WinStatus::Cts, 0), (1500, 0));
    assert_eq!(round(&mut rules, WinStatus::Cts, 0), (2000, 0));
    rules.hostages_rescued = 3;
    assert_eq!(
        round(&mut rules, WinStatus::Terrorists, 0),
        (0, 1500 + 2250)
    );
    rules.map.escape_zone = true;
    assert_eq!(round(&mut rules, WinStatus::Cts, 100), (0, 100 + 2250));
    // A bonus of exactly RR_LOSER_BONUS_MAX does not grow.
    rules.loser_bonus = 3000;
    (rules.map.escape_zone, rules.hostages_rescued) = (false, 0);
    assert_eq!(round(&mut rules, WinStatus::Cts, 0), (3000, 0));
}

/// MarkLivingPlayersOnTeamAsNotReceivingMoneyNextRound: of the team, the players with health who
/// are not dying or dead.
#[test]
fn only_the_living_of_the_team_get_no_money_next_round() {
    let (mut game, mut eng) = server(&[], &[], 1.0);
    for (ent, team, health, deadflag, marked) in [
        (1, Team::Terrorist, 1.0, DEAD_NO, true),
        (2, Team::CounterTerrorist, 100.0, DEAD_NO, false),
        (3, Team::Terrorist, 0.0, DEAD_NO, false),
        (4, Team::Terrorist, 100.0, DEAD_DEAD, false),
    ] {
        let player = Player {
            team: Some(team),
            ..Player::default()
        };
        game.players.insert(ent, player);
        let v = eng.ent_mut(ent).expect("the player");
        (v.health, v.deadflag) = (health, deadflag as _);
        super::money::mark_living_players(&mut game.players, &mut eng, Team::Terrorist);
        assert_eq!(
            game.players[&ent].receives_no_money_next_round, marked,
            "{ent}"
        );
    }
}

/// The limits of an account and of the start money. The clamp tests the limit first, so a limit
/// under 0 is the account itself.
#[test]
fn the_limits_of_the_money_are_tested_in_the_order_of_the_original() {
    let (game, mut eng) = server(&[], &[], 1.0);
    for (limit, account, amount, kept) in [
        (16000.0, 15000, 1000, 16000),
        (16000.0, 15000, 999, 15999),
        (16000.0, 300, -300, 0),
        (16000.0, 300, -301, 0),
        (-5.0, 0, -3, -5),
    ] {
        eng.cvar_set_float(CvarRef::Name("mp_maxmoney"), limit);
        let mut player = Player {
            account,
            ..Player::default()
        };
        crate::player::money::add_account(
            &mut player,
            &mut eng,
            &game.ids,
            1,
            amount,
            crate::player::money::RewardType::None,
            false,
            &Default::default(),
        );
        assert_eq!(
            player.account, kept,
            "{account} and {amount}, at most {limit}"
        );
        let mut body = kept.to_le_bytes().to_vec();
        body.push(0);
        assert_eq!(eng.sent.last().map(|(_, _, b)| b), Some(&body));
    }
    for (limit, start, kept) in [
        (999_999.0, 999_999.0, (999_999.0, 999_999.0)),
        (1_000_000.0, 1_000_000.0, (999_999.0, 999_999.0)),
        (500.0, 800.0, (500.0, 500.0)),
        (500.0, 500.5, (500.0, 500.5)),
        (500.0, -1.0, (500.0, 0.0)),
        (500.0, -0.5, (500.0, -0.5)),
        (-5.0, -3.0, (-5.0, -5.0)),
    ] {
        eng.cvar_set_float(CvarRef::Name("mp_maxmoney"), limit);
        eng.cvar_set_float(CvarRef::Name("mp_startmoney"), start);
        crate::player::money::check_start_money(&mut eng);
        let read = |name| eng.cvar_get_float(CvarRef::Name(name));
        assert_eq!((read("mp_maxmoney"), read("mp_startmoney")), kept);
    }
}

/// ReadMultiplayCvars: a round of at most 30000 s, nothing under 0, and no friendly fire in a free
/// for all. A value that is out of range is set in the cvar too.
#[test]
fn the_round_settings_are_bounded_and_the_cvar_is_set_to_match() {
    for (name, given, kept) in [
        ("mp_roundtime", "10", 10.0),
        ("mp_roundtime", "0.5", 0.5),
        ("mp_roundtime", "501", 500.0),
        ("mp_roundtime", "-1", 0.0),
        ("mp_freezetime", "70", 70.0),
        ("mp_freezetime", "-1", 0.0),
        ("mp_c4timer", "5", 5.0),
        ("mp_c4timer", "100", 100.0),
        ("mp_c4timer", "-1", 0.0),
        ("mp_limitteams", "40", 40.0),
        ("mp_limitteams", "-1", 0.0),
        ("mp_windifference", "0", 1.0),
        ("mp_maxrounds", "-1", 0.0),
        ("mp_winlimit", "-1", 0.0),
    ] {
        let (_, eng) = server(&[], &[(name, given)], 1.0);
        let value = eng.cvar_get_float(CvarRef::Name(name));
        assert_eq!(value, kept, "{name} {given}");
    }

    let round_time = |minutes| {
        server(&[], &[("mp_roundtime", minutes)], 1.0)
            .0
            .rules
            .round_time
    };
    assert_eq!(round_time("1.75"), 105);
    assert_eq!(round_time("501"), 30000);

    let cvars = [("mp_freeforall", "1"), ("mp_friendlyfire", "1")];
    let (_, eng) = server(&[], &cvars, 1.0);
    assert_eq!(eng.cvar_get_float(CvarRef::Name("mp_friendlyfire")), 0.0);
}

/// GameDLLInit registers the game cvars in its order, with the flags. The motdfile is the engine's
/// and is registered before them.
#[test]
fn the_game_cvars_are_registered_in_gamedllinit_order_with_their_flags() {
    let (_, eng) = server(&[], &[], 1.0);
    let got: Vec<(String, u32)> = eng
        .registered
        .iter()
        .filter(|(name, _)| name != "motdfile")
        .cloned()
        .collect();
    let want: Vec<(&str, u32)> = vec![
        ("displaysoundlist", 0),
        ("mp_timelimit", S),
        ("mp_friendlyfire", S),
        ("mp_infinite_ammo", S),
        ("mp_infinite_grenades", S),
        ("mp_flashlight", S),
        ("decalfrequency", S),
        ("mp_roundtime", S),
        ("mp_buytime", S),
        ("mp_freezetime", S),
        ("mp_c4timer", S),
        ("mp_autokick", S),
        ("mp_autokick_timeout", S),
        ("sv_restartround", S),
        ("sv_restart", S),
        ("mp_limitteams", S),
        ("mp_autoteambalance", S),
        ("mp_tkpunish", S),
        ("mp_hostagepenalty", S),
        ("mp_logmessages", S),
        ("mp_forcecamera", S),
        ("mp_forcechasecam", S),
        ("mp_mapvoteratio", S),
        ("mp_maxrounds", S),
        ("mp_winlimit", S),
        ("mp_windifference", S),
        ("mp_fadetoblack", S),
        ("mp_logdetail", S),
        ("mp_startmoney", S),
        ("mp_playerid", S),
        ("allow_spectators", S),
        ("mp_chattime", S),
        ("mp_kickpercent", S),
        ("mp_fragsleft", S | fcvar::UNLOGGED),
        ("mp_timeleft", S | fcvar::UNLOGGED),
        ("humans_join_team", S),
        ("mp_scoreboard_showhealth", S),
        ("mp_scoreboard_showmoney", S),
        ("mp_scoreboard_showdefkit", S),
        ("game_version", S),
        ("mp_maxmoney", S),
        ("mp_round_infinite", S),
        ("mp_hegrenade_penetration", 0),
        ("mp_nadedrops", 0),
        ("mp_weapondrop", 0),
        ("mp_ammodrop", 0),
        ("mp_roundrespawn_time", 0),
        ("mp_auto_reload_weapons", 0),
        ("mp_refill_bpammo_weapons", 0),
        ("mp_freeforall", S),
        ("mp_auto_join_team", 0),
        ("mp_max_teamkills", 0),
        ("mp_fraglimit", S),
        ("mp_round_restart_delay", S),
        ("showtriggers", 0),
        ("mp_hostage_hurtable", S),
        ("mp_hostage_fear", S),
        ("mp_roundover", S),
        ("mp_forcerespawn", S),
        ("mp_show_radioicon", 0),
        ("mp_show_scenarioicon", S),
        ("mp_old_bomb_defused_sound", 0),
        ("mp_item_staytime", S),
        ("mp_legacy_bombtarget_touch", 0),
        ("mp_respawn_immunitytime", S),
        ("mp_respawn_immunity_effects", S),
        ("mp_respawn_immunity_force_unset", S),
        ("mp_kill_filled_spawn", 0),
        ("mp_afk_bomb_drop_time", S),
        ("mp_buy_anywhere", S),
        ("mp_give_player_c4", S),
        ("mp_allow_point_servercommand", 0),
        ("mp_hullbounds_sets", 0),
        ("mp_unduck_method", 0),
        ("mp_weapons_allow_map_placed", S),
        ("ff_damage_reduction_bullets", S),
        ("ff_damage_reduction_grenade", S),
        ("ff_damage_reduction_grenade_self", S),
        ("ff_damage_reduction_other", S),
        ("mp_radio_timeout", S),
        ("mp_radio_maxinround", S),
        ("mp_falldamage", S),
        ("mp_ct_default_grenades", 0),
        ("mp_ct_give_player_knife", 0),
        ("mp_ct_default_weapons_secondary", 0),
        ("mp_ct_default_weapons_primary", 0),
        ("mp_t_default_grenades", 0),
        ("mp_t_give_player_knife", 0),
        ("mp_t_default_weapons_secondary", 0),
        ("mp_t_default_weapons_primary", 0),
        ("mp_default_weapons_random", 0),
        ("mp_free_armor", 0),
        ("mp_team_flash", 0),
        ("sv_allchat", 0),
        ("sv_safe_chat", 0),
        ("sv_autobunnyhopping", 0),
        ("sv_enablebunnyhopping", 0),
        ("mp_plant_c4_anywhere", 0),
        ("mp_give_c4_frags", 0),
        ("mp_hostages_rescued_ratio", 0),
        ("mp_legacy_vehicle_block", 0),
        ("mp_dying_time", 0),
        ("mp_deathmsg_flags", 0),
        ("mp_assist_damage_threshold", 0),
        ("mp_freezetime_duck", 0),
        ("mp_freezetime_jump", 0),
        ("mp_jump_height", S),
        ("mp_longjump_cooldown", 0),
        ("mp_defuser_allocation", 0),
        ("mp_location_area_info", 0),
        ("mp_chat_loc_fallback", 0),
        ("mp_item_respawn_time", S),
        ("mp_weapon_respawn_time", S),
        ("mp_ammo_respawn_time", S),
        ("mp_vote_flags", 0),
        ("mp_votemap_min_time", 0),
        ("mp_randomspawn", S),
        ("bot_enable", 0),
        ("hostage_ai_enable", 0),
        ("mp_logkills", S),
        ("mp_playerid_showhealth", 0),
        ("mp_playerid_field", 0),
        ("mp_stamina_restore_rate", 0),
        ("mp_flymove_method", 0),
        ("mp_knockback", 0),
        ("mp_knife_wall_sparks", 0),
        ("mp_show_bomb_timer", 0),
        ("voice_serverdebug", 0),
        ("sv_alltalk", S),
        // The engine owns sv_clienttrace; GameDLLInit looks it up rather than re-registering it.
    ];
    let want: Vec<(String, u32)> = want.into_iter().map(|(n, f)| (n.to_string(), f)).collect();
    assert_eq!(got, want);
    // A duplicate would make the engine's Cvar_RegisterVariable print "Can't register
    // variable" at every map start. The test double records all requests, including duplicates.
    assert!(!eng
        .cvar_registration_calls
        .iter()
        .any(|name| name == "sv_clienttrace"));
}

/// The periodic think locks the movement cvars the round restart sets.
#[test]
fn the_periodic_think_sets_the_movement_cvars() {
    let (mut game, mut eng) = server(
        &[],
        &[
            ("sv_accelerate", "10"),
            ("sv_friction", "4"),
            ("sv_stopspeed", "100"),
        ],
        1.0,
    );
    frame(&mut game, &mut eng, 1.0);
    assert_eq!(eng.cvar_get_float(CvarRef::Name("sv_accelerate")), 5.0);
    assert_eq!(eng.cvar_get_float(CvarRef::Name("sv_friction")), 4.0);
    assert_eq!(eng.cvar_get_float(CvarRef::Name("sv_stopspeed")), 75.0);
}

/// A lone CT joining an empty server: NeededPlayersCheck finds no spawnable T, so every player gets
/// "#Game_scoring" on the console and no round ends. The original:
/// CHalfLifeMultiplay::NeededPlayersCheck.
#[test]
fn a_lone_ct_gets_game_scoring_and_no_round_ends() {
    let (mut game, mut eng) = server(&["info_player_start"], &[], 1.0);
    game.client_put_in_server(&mut eng, 1);
    game.player_pre_think(&mut eng, 1);
    game.player_pre_think(&mut eng, 1);
    assert!(game.client_command(&mut eng, 1, "jointeam 1"));
    assert!(game.client_command(&mut eng, 1, "joinclass 1"));
    eng.sent.clear();
    game.player_pre_think(&mut eng, 1);
    let text_kind = game.ids.get(Msg::TextMsg);
    assert!(
        eng.sent.iter().any(|(d, k, b)| *k == text_kind
            && *d == MsgDest::All
            && b == &text(HUD_PRINTCONSOLE, &["#Game_scoring"])),
        "the lone player waits for an opponent"
    );
    assert_eq!(game.rules.win_status, WinStatus::None);
    assert!(!game.rules.game_started);
}

/// The restart round ends with CleanUpMap's decal reset, one event to everyone: flags FEV_GLOBAL |
/// FEV_RELIABLE, no invoker, the decal_reset index, delay 0 and zero args.
#[test]
fn the_restart_round_plays_the_decal_reset_event_once() {
    let (mut game, mut eng) = server(&["func_bomb_target"], &[], 1.0);
    // The decal reset is precached by ClientPrecache, which the worldspawn runs.
    game.key_value(&mut eng, 1, "classname", "worldspawn");
    assert!(game.spawn(&mut eng, 1));
    frame(&mut game, &mut eng, 1.0);
    frame(&mut game, &mut eng, 9.0);
    frame(&mut game, &mut eng, 309.0);
    eng.events.clear();
    frame(&mut game, &mut eng, 314.0);

    let index = eng
        .event_names
        .iter()
        .position(|n| n == "events/decal_reset.sc")
        .map(|i| i as u16 + 1)
        .expect("the decal reset is precached");
    assert_eq!(
        eng.events,
        vec![(6, None, index, 0.0, EventArgs::default())],
    );
}

/// The restart round's CleanUpMap removes every "grenade", so a thrown grenade or a planted C4 does
/// not live into the next round (UTIL_RemoveOther("grenade")).
#[test]
fn the_restart_round_removes_the_grenades() {
    let (mut game, mut eng) = server(&["func_bomb_target"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    frame(&mut game, &mut eng, 9.0);
    frame(&mut game, &mut eng, 309.0);
    let grenade = eng.create_entity().expect("a free edict");
    eng.ent_mut(grenade).unwrap().classname = "grenade".to_string();
    eng.removed.clear();
    frame(&mut game, &mut eng, 314.0);
    assert!(eng.marked_for_removal(grenade));
}

/// Joins client `ent` to `team` (1 Terrorist, 2 CT) as a player does: the connection, two
/// PreThinks for the team select, `jointeam`, `joinclass 1`, then the PreThink that runs
/// GetIntoGame. `eng.sent` is left with what that last PreThink sent.
fn join(game: &mut Game, eng: &mut Double, ent: u16, team: u8) {
    game.client_put_in_server(eng, ent);
    game.player_pre_think(eng, ent);
    game.player_pre_think(eng, ent);
    assert!(game.client_command(eng, ent, &format!("jointeam {team}")));
    assert!(game.client_command(eng, ent, "joinclass 1"));
    eng.sent.clear();
    game.player_pre_think(eng, ent);
}

/// A 1v1 that has started: a CT (client 1) and a T (client 4) join at 1.0, and the restart that
/// follows the game commencing runs at 4.0.
fn started_match(classnames: &[&str], cvars: &[(&str, &str)]) -> (Game, Double) {
    let (mut game, mut eng) = server(classnames, cvars, 1.0);
    frame(&mut game, &mut eng, 1.0);
    join(&mut game, &mut eng, 1, 2);
    join(&mut game, &mut eng, 4, 1);
    frame(&mut game, &mut eng, 4.0);
    (game, eng)
}

/// Kills client `ent`: the entity's deadflag and the player row, as the death does.
fn kill(eng: &mut Double, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.deadflag = DEAD_DEAD as u8;
    }
}

/// Runs CheckWinConditions at `t` and returns what it sent.
fn check(game: &mut Game, eng: &mut Double, t: f32) -> Vec<(MsgDest, u8, Vec<u8>)> {
    eng.set_time(t);
    eng.sent.clear();
    game.rules
        .check_win_conditions(eng, &game.ids, &mut game.players, &Default::default());
    eng.sent.clone()
}

/// The TeamInfo or ScoreInfo body of a team name, for the entity `ent`.
fn team_info_body(ent: u8, name: &str) -> Vec<u8> {
    let mut body = vec![ent];
    body.extend_from_slice(name.as_bytes());
    body.push(0);
    body
}

/// The first game's commencing round: a CT and then a T join at 1.0 and 2.0, the 3 s restart makes
/// the round start at 5.0, and the restart's Think runs at 5.0. The original:
/// CHalfLifeMultiplay::NeededPlayersCheck(float).
#[test]
fn the_second_team_to_join_starts_the_game_as_a_draw_and_the_restart_resets_the_scores() {
    let (mut game, mut eng) = server(&["info_player_start"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    join(&mut game, &mut eng, 1, 2);
    assert!(
        !game.rules.game_started,
        "a lone CT does not start the game"
    );

    eng.set_time(2.0);
    join(&mut game, &mut eng, 3, 1);
    assert_eq!(
        of_kind(&game, &eng.sent, Msg::TextMsg),
        vec![text(HUD_PRINTCENTER, &["#Game_Commencing"])],
        "the T's GetIntoGame announces the commencing round"
    );
    assert_eq!(game.rules.win_status, WinStatus::Draw);
    assert_eq!(game.rules.restart_round_time, 5.0, "the restart is 3 s on");
    assert!(!game.rules.freeze_period, "the freeze is off");
    assert!(game.rules.game_started);

    let sent = frame(&mut game, &mut eng, 5.0);
    // The complete reset sends both team scores. Then the m_fInitHUD block sends them to each of
    // the two players, CT then T, for the reset and for the respawn.
    let scores = [team_score("CT", 0), team_score("TERRORIST", 0)];
    assert_eq!(
        of_kind(&game, &sent, Msg::TeamScore),
        vec![scores; 5].concat(),
        "the complete reset and the inline HUD blocks send both team scores at zero"
    );
    assert_eq!(game.rules.restart_round_time, 0.0, "the restart ran");
}

/// FPlayerCanRespawn, and the spectator branch of GetIntoGame: a player who joins more than 20 s
/// into the round, with both teams present, does not spawn. It is a respawnable spectator, the team
/// and the location go to everyone, and with mp_fadetoblack 1 the screen fades out first.
#[test]
fn a_player_who_joins_after_twenty_seconds_spectates_and_the_screen_fades() {
    let (mut game, mut eng) = server(&["info_player_start"], &[("mp_fadetoblack", "1")], 1.0);
    frame(&mut game, &mut eng, 1.0);
    join(&mut game, &mut eng, 1, 2);
    eng.set_time(2.0);
    join(&mut game, &mut eng, 3, 1);
    frame(&mut game, &mut eng, 5.0);
    assert_eq!(
        game.rules.round_start_time, 5.0,
        "the round starts at the restart"
    );

    // 26.0 is 21 s after the round start (GetRoundRespawnTime is 20 s).
    eng.set_time(26.0);
    join(&mut game, &mut eng, 4, 1);
    let sent = eng.sent.clone();

    let v = eng.ent(4).expect("client 4 exists");
    assert_eq!(v.deadflag, DEAD_RESPAWNABLE as u8);
    assert_ne!(v.flags & FL_SPECTATOR, 0, "the entity is a spectator");
    assert_eq!(
        i32::from(eng.ent(4).expect("client 4").deadflag),
        DEAD_RESPAWNABLE
    );

    let fade = game.ids.get(Msg::ScreenFade);
    let first_to_it = sent
        .iter()
        .find(|(d, _, _)| *d == MsgDest::One(4))
        .map(|(_, k, b)| (*k, b.clone()));
    assert_eq!(
        first_to_it,
        Some((fade, vec![0x00, 0x30, 0x00, 0x30, 5, 0, 0, 0, 0, 255])),
        "the fade to black is the first message to the player"
    );

    let team_info = game.ids.get(Msg::TeamInfo);
    let location = game.ids.get(Msg::Location);
    let score_info = game.ids.get(Msg::ScoreInfo);
    assert!(sent.contains(&(MsgDest::All, team_info, team_info_body(4, "TERRORIST"))));
    assert!(sent.contains(&(MsgDest::All, location, vec![4, 0])));
    assert!(sent.contains(&(MsgDest::All, score_info, vec![4, 0, 0, 0, 0, 0, 0, 1, 0])));
}

/// CheckRoundTimeExpired, and FPlayerCanRespawn: a time-out round end on a bomb map sets
/// the round start 60 s on, but the real start decides who may spawn. A player who joins in the 5 s
/// before the restart waits for it.
#[test]
fn a_player_who_joins_before_a_time_out_restart_waits_for_it() {
    let (mut game, mut eng) = server(&["info_player_start", "func_bomb_target"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    join(&mut game, &mut eng, 1, 2);
    join(&mut game, &mut eng, 4, 1);
    frame(&mut game, &mut eng, 4.0);
    frame(&mut game, &mut eng, 10.0);
    frame(&mut game, &mut eng, 310.0);
    assert_eq!(
        game.rules.round_start_time, 370.0,
        "the round start is now + 60 (mp:3111)"
    );
    assert_eq!(game.rules.restart_round_time, 315.0);

    eng.set_time(311.0);
    join(&mut game, &mut eng, 5, 1);
    let v = eng.ent(5).expect("client 5 exists");
    assert_ne!(v.flags & FL_SPECTATOR, 0, "the player did not spawn");
    assert_eq!(i32::from(v.deadflag), DEAD_RESPAWNABLE);
}

/// TeamExterminationCheck, Round_Cts and the mp_round_restart_delay restart: the
/// last Terrorist dead ends the round for the CTs once. A second check in the same round sends
/// nothing.
#[test]
fn the_last_terrorist_dying_gives_the_round_to_the_cts_once() {
    let (mut game, mut eng) = started_match(&["info_player_start"], &[]);
    kill(&mut eng, 4);

    let sent = check(&mut game, &mut eng, 20.0);
    let audio = [&[0u8][..], b"%!MRAD_ctwin\0", &100i16.to_le_bytes()].concat();
    assert_eq!(of_kind(&game, &sent, Msg::SendAudio), vec![audio]);
    assert_eq!(
        game.rules.account_ct, 3000,
        "the CT reward without a bomb target"
    );
    assert_eq!(
        of_kind(&game, &sent, Msg::TeamScore),
        vec![team_score("CT", 1), team_score("TERRORIST", 0)]
    );
    assert_eq!(
        of_kind(&game, &sent, Msg::TextMsg),
        vec![text(HUD_PRINTCENTER, &["#CTs_Win"])]
    );
    assert_eq!(game.rules.win_status, WinStatus::Cts);
    assert_eq!(game.rules.restart_round_time, 25.0, "the restart is 5 s on");

    let sent = check(&mut game, &mut eng, 21.0);
    assert!(sent.is_empty(), "the round is already decided: {sent:?}");
    assert_eq!(game.rules.account_ct, 3000);
    assert_eq!(game.rules.ct_wins, 1);
}

/// The same round end on a bomb map pays the CTs REWARD_BOMB_DEFUSED, 3250.
#[test]
fn a_cts_win_on_a_bomb_map_pays_the_bomb_reward() {
    let (mut game, mut eng) = started_match(&["info_player_start", "func_bomb_target"], &[]);
    kill(&mut eng, 4);
    check(&mut game, &mut eng, 20.0);
    assert_eq!(game.rules.account_ct, 3250);
}

/// The mirror of the test above: the CT dying gives the round to the Terrorists, with the 3000
/// Terrorist reward and TextMsg "#Terrorists_Win".
#[test]
fn the_last_ct_dying_gives_the_round_to_the_terrorists() {
    let (mut game, mut eng) = started_match(&["info_player_start"], &[]);
    kill(&mut eng, 1);

    let sent = check(&mut game, &mut eng, 20.0);
    let audio = [&[0u8][..], b"%!MRAD_terwin\0", &100i16.to_le_bytes()].concat();
    assert_eq!(of_kind(&game, &sent, Msg::SendAudio), vec![audio]);
    assert_eq!(game.rules.account_t, 3000);
    assert_eq!(
        of_kind(&game, &sent, Msg::TeamScore),
        vec![team_score("CT", 0), team_score("TERRORIST", 1)]
    );
    assert_eq!(
        of_kind(&game, &sent, Msg::TextMsg),
        vec![text(HUD_PRINTCENTER, &["#Terrorists_Win"])]
    );
    assert_eq!(game.rules.win_status, WinStatus::Terrorists);
    assert_eq!(game.rules.restart_round_time, 25.0);
}

/// The same round end on a bomb map pays the Terrorists REWARD_BOMB_EXPLODED, 3250.
#[test]
fn a_terrorist_win_on_a_bomb_map_pays_the_bomb_reward() {
    let (mut game, mut eng) = started_match(&["info_player_start", "func_bomb_target"], &[]);
    kill(&mut eng, 1);
    check(&mut game, &mut eng, 20.0);
    assert_eq!(game.rules.account_t, 3250);
}

/// Round_Cts: a round won while the players are needed pays the money but counts no win and sends
/// no TeamScore. CheckWinConditions cannot reach this with the flag set, since NeededPlayersCheck
/// and the extermination check test the same spawnable counts, so
/// this calls Round_Cts directly.
#[test]
fn a_round_won_while_players_are_needed_adds_no_team_score_win() {
    let (mut game, mut eng) = started_match(&["info_player_start"], &[]);
    eng.sent.clear();
    game.rules.needed_players = true;
    game.rules.round_end(
        &mut eng,
        &game.ids,
        &mut game.players,
        &Default::default(),
        WinStatus::Cts,
        crate::multiplay::event::CTS_WIN,
    );
    assert_eq!(game.rules.ct_wins, 0, "no win is counted");
    assert_eq!(game.rules.account_ct, 3000, "the money is still paid");
    assert!(
        of_kind(&game, &eng.sent, Msg::TeamScore).is_empty(),
        "no TeamScore is sent"
    );
}

/// ClientDisconnect, and ClientDisconnected: in a 1v1 the Terrorist leaves. Everyone gets the
/// notice, the score, team and location are cleared, the CT is told the Terrorist is dead, and the
/// CT alone is "#Game_scoring" with no round end.
#[test]
fn a_terrorist_leaving_a_one_v_one_leaves_the_ct_scoring() {
    let (mut game, mut eng) = started_match(&["info_player_start"], &[]);
    game.client_user_info_changed(&mut eng, 4, "\\name\\bob");
    eng.sent.clear();
    game.client_disconnect(&mut eng, 4);
    let sent = eng.sent.clone();

    let score_attrib = game.ids.get(Msg::ScoreAttrib);
    let score_info = game.ids.get(Msg::ScoreInfo);
    let team_info = game.ids.get(Msg::TeamInfo);
    let location = game.ids.get(Msg::Location);
    assert_eq!(
        of_kind(&game, &sent, Msg::TextMsg),
        vec![
            text(HUD_PRINTNOTIFY, &["#Game_disconnected", "bob"]),
            text(HUD_PRINTCONSOLE, &["#Game_scoring"]),
        ],
        "the notice, then the scoring wait, and no round end"
    );
    assert!(sent.contains(&(MsgDest::One(1), score_attrib, vec![4, 1])));
    assert!(sent.contains(&(MsgDest::All, score_info, vec![4, 0, 0, 0, 0, 0, 0, 0, 0])));
    assert!(sent.contains(&(MsgDest::All, team_info, team_info_body(4, "UNASSIGNED"))));
    assert!(sent.contains(&(MsgDest::All, location, vec![4, 0])));
    assert!(of_kind(&game, &sent, Msg::SendAudio).is_empty());
    assert_eq!(game.rules.win_status, WinStatus::None);
    assert_eq!(game.rules.restart_round_time, 0.0);
}

/// The last player leaving draws the round: TerminateRound's else branch runs
/// Round_Draw, which is "#Round_Draw" in the centre and the rounddraw sentence, then the
/// restart 5 s on. The Terrorist leaves first, as in the 1v1 test.
#[test]
fn the_last_player_leaving_draws_the_round_and_restarts_in_five_seconds() {
    let (mut game, mut eng) = started_match(&["info_player_start"], &[]);
    game.client_user_info_changed(&mut eng, 1, "\\name\\alice");
    game.client_user_info_changed(&mut eng, 4, "\\name\\bob");
    game.client_disconnect(&mut eng, 4);

    eng.set_time(20.0);
    eng.sent.clear();
    game.client_disconnect(&mut eng, 1);
    let sent = eng.sent.clone();
    assert_eq!(
        of_kind(&game, &sent, Msg::TextMsg),
        vec![
            text(HUD_PRINTNOTIFY, &["#Game_disconnected", "alice"]),
            text(HUD_PRINTCONSOLE, &["#Game_scoring"]),
            text(HUD_PRINTCENTER, &["#Round_Draw"]),
        ]
    );
    let audio = [&[0u8][..], b"%!MRAD_rounddraw\0", &100i16.to_le_bytes()].concat();
    assert_eq!(of_kind(&game, &sent, Msg::SendAudio), vec![audio]);
    assert_eq!(game.rules.win_status, WinStatus::Draw);
    assert_eq!(game.rules.restart_round_time, 25.0);
}

/// Makes client `observer` watch `target` in-eye, as Observer_SetMode leaves it: iuser1 the mode,
/// iuser2 the target, m_hObserverTarget set.
fn watch(game: &mut Game, eng: &mut Double, observer: u16, target: u16) {
    if let Some(v) = eng.ent_mut(observer) {
        v.iuser1 = crate::player::OBS_IN_EYE;
        v.iuser2 = i32::from(target);
    }
    game.players
        .get_mut(&observer)
        .expect("observer")
        .observer_target = Some(target);
}

/// ClientDisconnected: an observer watching the player who leaves enters its mode again
/// (Observer_SetMode) and moves to the next player in slot order. The client sees its view jump to
/// that player's origin, its iuser2 change to the slot, and SpecHealth2 with the new target's
/// health and slot.
#[test]
fn an_observer_of_a_leaving_player_moves_to_the_next_player() {
    let (mut game, mut eng) = server(&[], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    join(&mut game, &mut eng, 1, 2);
    join(&mut game, &mut eng, 4, 1);
    join(&mut game, &mut eng, 2, 2);
    frame(&mut game, &mut eng, 4.0);
    assert_eq!(eng.ent(2).expect("ct").iuser1, crate::player::OBS_NONE);
    if let Some(v) = eng.ent_mut(2) {
        v.origin = [128.0, -64.0, 36.0];
        v.health = 87.0;
    }
    watch(&mut game, &mut eng, 1, 4);

    eng.set_time(10.0);
    eng.sent.clear();
    game.client_disconnect(&mut eng, 4);

    let v = eng.ent(1).expect("observer");
    assert_eq!((v.iuser1, v.iuser2), (crate::player::OBS_IN_EYE, 2));
    assert_eq!(v.origin, [128.0, -64.0, 36.0]);
    assert_eq!(game.players[&1].observer_target, Some(2));
    let spec_health = game.ids.get(Msg::SpecHealth2);
    assert!(eng
        .sent
        .contains(&(MsgDest::One(1), spec_health, vec![87, 2])));
}

/// ClientDisconnected, with no one else to watch: Observer_SetMode finds no target and the observer
/// roams with "#Spec_NoTarget" in the centre and iuser2 0.
#[test]
fn an_observer_with_no_one_left_to_watch_roams() {
    let (mut game, mut eng) = started_match(&["info_player_start"], &[]);
    watch(&mut game, &mut eng, 1, 4);
    eng.set_time(10.0);
    eng.sent.clear();
    game.client_disconnect(&mut eng, 4);

    let v = eng.ent(1).expect("observer");
    assert_eq!((v.iuser1, v.iuser2), (crate::player::OBS_ROAMING, 0));
    assert_eq!(game.players[&1].observer_target, None);
    let center = game.ids.get(Msg::TextMsg);
    assert!(eng.sent.contains(&(
        MsgDest::One(1),
        center,
        text(HUD_PRINTCENTER, &["#Spec_NoTarget"])
    )));
}

/// RestartRound's autobalance: three CTs and one T at a restart are two apart, so the warning goes
/// out once. The next restart with the same teams is the second round in a row, and the warning
/// does not repeat.
#[test]
fn autobalance_warns_once_when_the_teams_stay_two_apart() {
    // mp_limitteams 0 turns the stacking check off (TeamStacked), so the third CT can join; with
    // the default of 2 it is refused.
    let (mut game, mut eng) = server(&["info_player_start"], &[("mp_limitteams", "0")], 1.0);
    frame(&mut game, &mut eng, 1.0);
    join(&mut game, &mut eng, 1, 2);
    join(&mut game, &mut eng, 3, 2);
    join(&mut game, &mut eng, 5, 2);
    join(&mut game, &mut eng, 4, 1);
    let warning = text(HUD_PRINTCENTER, &["#Auto_Team_Balance_Next_Round"]);

    let sent = frame(&mut game, &mut eng, 4.0);
    let texts = of_kind(&game, &sent, Msg::TextMsg);
    assert_eq!(
        texts.iter().filter(|b| **b == warning).count(),
        1,
        "the first restart warns: {texts:?}"
    );

    eng.cvar_set_float(CvarRef::Name("sv_restart"), 1.0);
    frame(&mut game, &mut eng, 6.0);
    let sent = frame(&mut game, &mut eng, 7.0);
    assert_eq!(game.rules.restart_round_time, 0.0, "the restart ran at 7.0");
    let texts = of_kind(&game, &sent, Msg::TextMsg);
    assert!(
        !texts.contains(&warning),
        "the second restart in a row does not warn: {texts:?}"
    );
}

/// With mp_autoteambalance 0 the autobalance warning is never sent.
#[test]
fn autobalance_is_silent_with_mp_autoteambalance_0() {
    let (mut game, mut eng) = server(&["info_player_start"], &[("mp_autoteambalance", "0")], 1.0);
    frame(&mut game, &mut eng, 1.0);
    join(&mut game, &mut eng, 1, 2);
    join(&mut game, &mut eng, 3, 2);
    join(&mut game, &mut eng, 5, 2);
    join(&mut game, &mut eng, 4, 1);
    let sent = frame(&mut game, &mut eng, 4.0);
    let warning = text(HUD_PRINTCENTER, &["#Auto_Team_Balance_Next_Round"]);
    assert!(!of_kind(&game, &sent, Msg::TextMsg).contains(&warning));
}

/// GetIntoGame clears m_bNotKilled, so Spawn resends the HUD hide bits: HideWeapon the team select
/// already sent goes out again with the spawn, though nothing changed.
#[test]
fn the_join_spawn_resends_the_hide_weapon_the_team_select_sent() {
    let (mut game, mut eng) = server(&["info_player_start"], &[], 1.0);
    game.client_put_in_server(&mut eng, 1);
    eng.sent.clear();
    game.player_pre_think(&mut eng, 1);
    game.player_pre_think(&mut eng, 1);
    let hide = game.ids.get(Msg::HideWeapon);
    let at_team_select: Vec<Vec<u8>> = eng
        .sent
        .iter()
        .filter(|(_, k, _)| *k == hide)
        .map(|(_, _, b)| b.clone())
        .collect();
    assert_eq!(at_team_select.len(), 1, "the team select sends HideWeapon");

    assert!(game.client_command(&mut eng, 1, "jointeam 2"));
    assert!(game.client_command(&mut eng, 1, "joinclass 1"));
    eng.sent.clear();
    game.player_pre_think(&mut eng, 1);
    assert_eq!(
        of_kind(&game, &eng.sent, Msg::HideWeapon),
        [vec![3], at_team_select[0].clone()],
        "the spawn hides the weapons, then the default items show the same bits again"
    );
}

/// The index of the first message of kind `msg` sent to `dest`.
fn first_to(
    game: &Game,
    sent: &[(MsgDest, u8, Vec<u8>)],
    msg: Msg,
    dest: MsgDest,
) -> Option<usize> {
    let kind = game.ids.get(msg);
    sent.iter().position(|(d, k, _)| *k == kind && *d == dest)
}

/// sv_restart is a complete reset: Reset clears m_bNotKilled, so each respawning player's Spawn
/// resets the HUD, and OnSpawnEquip's RemoveAllItems calls UpdateClientData inline. The restart
/// frame sends ResetHUD, the HUD block and HideWeapon to each player before its BarTime. The
/// RoundTime of that block reads the freeze time. The reset itself sends the HUD block to every
/// human first (ForceClientDllUpdate).
#[test]
fn an_sv_restart_sends_the_hud_block_inline_before_bartime() {
    let (mut game, mut eng) = started_match(&["info_player_start"], &[("mp_freezetime", "6")]);
    eng.cvar_set_float(CvarRef::Name("sv_restart"), 1.0);
    // The cvar is read and the restart announced at the first think, then the restart runs
    // one second on (RestartRoundCheck).
    let mut t = 5.0;
    let mut announced = false;
    let sent = loop {
        let sent = frame(&mut game, &mut eng, t);
        if game.rules.restart_round_time != 0.0 {
            announced = true;
        } else if announced {
            break sent;
        }
        t += 1.0;
        assert!(t < 20.0, "the restart runs");
    };
    for ent in [1u16, 4] {
        let dest = MsgDest::One(ent);
        let bar = first_to(&game, &sent, Msg::BarTime, dest).expect("Spawn sends BarTime");
        let reset =
            first_to(&game, &sent, Msg::ResetHUD, dest).expect("the restart sends ResetHUD");
        assert!(
            reset < bar,
            "ResetHUD comes before BarTime for client {ent}: {sent:?}"
        );
        let hide =
            first_to(&game, &sent, Msg::HideWeapon, dest).expect("the restart sends HideWeapon");
        assert!(
            hide < bar,
            "HideWeapon comes before BarTime for client {ent}"
        );
        // The block of the reset still has the old clock, the one of the Spawn has the new one.
        let kind = game.ids.get(Msg::RoundTime);
        let mut clocks = sent[..bar]
            .iter()
            .filter(|(d, k, _)| *k == kind && *d == dest);
        assert_eq!(
            clocks.next_back().expect("the HUD block sends RoundTime").2,
            6i16.to_le_bytes(),
            "the round time at the restart is the freeze time for client {ent}"
        );
    }
}

/// A round restart that is not a complete reset runs no Reset, so m_bNotKilled stays true for a
/// player who was spawned at the game commencing. Its Spawn does not reset the HUD, and
/// OnSpawnEquip skips the default items, so the HUD block waits for the next PreThink.
#[test]
fn a_round_restart_sends_no_inline_hud_block_to_a_living_player() {
    let (mut game, mut eng) = started_match(&["info_player_start", "func_bomb_target"], &[]);
    // The freeze ends, then the round is over and the next round restarts: the freeze is on
    // again in the restart frame.
    let mut t = 5.0;
    let mut round_over = false;
    let sent = loop {
        let sent = frame(&mut game, &mut eng, t);
        if !game.rules.freeze_period {
            round_over = true;
        } else if round_over {
            break sent;
        }
        let v = eng.ent_mut(1).expect("client 1");
        v.velocity = [250.0, 0.0, 0.0];
        v.punchangle = [-2.0, 0.0, 0.0];
        t += 1.0;
        assert!(t < 400.0, "the round restarts");
    };
    for ent in [1u16, 4] {
        assert_eq!(
            first_to(&game, &sent, Msg::ResetHUD, MsgDest::One(ent)),
            None,
            "a living client keeps its HUD: no inline ResetHUD for client {ent}"
        );
    }
    // GetPlayerSpawnSpot.
    let v = eng.ent(1).expect("client 1");
    assert_eq!(
        (v.velocity, v.punchangle),
        ([0.0; 3], [0.0; 3]),
        "it stands still"
    );
}

/// GetIntoGame's spawn sends the HUD block inline: ResetHUD comes before BarTime in the same frame.
#[test]
fn the_join_spawn_sends_resethud_before_bartime() {
    let (mut game, mut eng) = server(&["info_player_start"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    join(&mut game, &mut eng, 1, 2);
    let dest = MsgDest::One(1);
    let reset = first_to(&game, &eng.sent, Msg::ResetHUD, dest).expect("the join sends ResetHUD");
    let bar = first_to(&game, &eng.sent, Msg::BarTime, dest).expect("Spawn sends BarTime");
    assert!(reset < bar, "ResetHUD before BarTime: {:?}", eng.sent);
    assert_eq!(of_kind(&game, &eng.sent, Msg::ResetHUD).len(), 1);
}

/// A client with a name, put in the server and through its two team-select PreThinks, with
/// the messages of that cleared.
fn put_in(game: &mut Game, eng: &mut Double, ent: u16, name: &str) {
    game.client_user_info_changed(eng, ent, &format!("\\name\\{name}\\"));
    game.client_put_in_server(eng, ent);
    game.player_pre_think(eng, ent);
    game.player_pre_think(eng, ent);
    eng.sent.clear();
}

/// jointeam 1 sends the class menu to the joiner, then TeamInfo and ScoreAttrib, then the join
/// notice to everyone, in that order.
#[test]
fn jointeam_1_sends_the_class_menu_then_the_team_to_everyone() {
    let (mut game, mut eng) = server(&["info_player_start"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    put_in(&mut game, &mut eng, 1, "tester");
    assert!(game.client_command(&mut eng, 1, "jointeam 1"));
    let ids = &game.ids;
    assert_eq!(
        eng.sent,
        vec![
            (
                MsgDest::One(1),
                ids.get(Msg::VGUIMenu),
                vec![26, 31, 0, 255, 0, b' ', 0]
            ),
            (
                MsgDest::All,
                ids.get(Msg::TeamInfo),
                [&[1u8][..], b"TERRORIST\0"].concat()
            ),
            // The joiner is still DEAD_DEAD before it spawns, so SetScoreAttrib sets the dead bit,
            // state 1.
            (MsgDest::One(1), ids.get(Msg::ScoreAttrib), vec![1, 1]),
            (
                MsgDest::All,
                ids.get(Msg::TextMsg),
                text(HUD_PRINTNOTIFY, &["#Game_join_terrorist", "tester"]),
            ),
        ]
    );
}

/// jointeam 2 is the counter-terrorist version of the same sequence.
#[test]
fn jointeam_2_sends_the_counter_terrorist_versions() {
    let (mut game, mut eng) = server(&["info_player_start"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    put_in(&mut game, &mut eng, 1, "tester");
    assert!(game.client_command(&mut eng, 1, "jointeam 2"));
    let ids = &game.ids;
    assert_eq!(
        eng.sent,
        vec![
            (
                MsgDest::One(1),
                ids.get(Msg::VGUIMenu),
                vec![27, 31, 0, 255, 0, b' ', 0]
            ),
            (
                MsgDest::All,
                ids.get(Msg::TeamInfo),
                [&[1u8][..], b"CT\0"].concat()
            ),
            // Dead bit, as in the terrorist case.
            (MsgDest::One(1), ids.get(Msg::ScoreAttrib), vec![1, 1]),
            (
                MsgDest::All,
                ids.get(Msg::TextMsg),
                text(HUD_PRINTNOTIFY, &["#Game_join_ct", "tester"]),
            ),
        ]
    );
}

/// While the appearance menu is up, jointeam is `#Command_Not_Available` and changes nothing.
#[test]
fn jointeam_while_the_appearance_menu_is_up_is_not_available() {
    let (mut game, mut eng) = server(&["info_player_start"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    put_in(&mut game, &mut eng, 1, "tester");
    assert!(game.client_command(&mut eng, 1, "jointeam 1"));
    eng.sent.clear();
    assert!(game.client_command(&mut eng, 1, "jointeam 2"));
    let not_available = game.ids.get(Msg::TextMsg);
    assert_eq!(
        eng.sent,
        vec![(
            MsgDest::One(1),
            not_available,
            text(HUD_PRINTCENTER, &["#Command_Not_Available"]),
        )]
    );
    assert_eq!(game.players[&1].team, Some(Team::Terrorist));
}

/// With mp_limitteams 1, two terrorists and one CT refuse a third terrorist: the stacking message,
/// then the team menu again, and the team does not change (TeamStacked).
#[test]
fn a_third_terrorist_is_refused_with_mp_limitteams_1() {
    let (mut game, mut eng) = server(&["info_player_start"], &[("mp_limitteams", "1")], 1.0);
    frame(&mut game, &mut eng, 1.0);
    // The CT goes first: with mp_limitteams 1, a second terrorist against no CT is already stacked
    // (TeamStacked), so the terrorists would be refused.
    join(&mut game, &mut eng, 1, 2);
    join(&mut game, &mut eng, 2, 1);
    join(&mut game, &mut eng, 3, 1);
    put_in(&mut game, &mut eng, 4, "tester");
    assert!(game.client_command(&mut eng, 4, "jointeam 1"));
    let ids = &game.ids;
    assert_eq!(
        eng.sent,
        vec![
            (
                MsgDest::One(4),
                ids.get(Msg::TextMsg),
                text(HUD_PRINTCENTER, &["#Too_Many_Terrorists"]),
            ),
            (
                MsgDest::One(4),
                ids.get(Msg::VGUIMenu),
                vec![2, 19, 0, 255, 0, b' ', 0]
            ),
        ]
    );
    assert_eq!(game.players[&4].team, None);
}

/// jointeam 5 with one terrorist and no CT picks the CTs: SelectDefaultTeam takes the smaller team.
#[test]
fn a_random_join_with_one_terrorist_picks_the_counter_terrorists() {
    let (mut game, mut eng) = server(&["info_player_start"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    join(&mut game, &mut eng, 1, 1);
    put_in(&mut game, &mut eng, 2, "tester");
    assert!(game.client_command(&mut eng, 2, "jointeam 5"));
    assert_eq!(game.players[&2].team, Some(Team::CounterTerrorist));
}

/// A player who changed team once and is dead gets `#Only_1_Team_Change` and keeps its team.
#[test]
fn a_dead_player_who_changed_team_once_keeps_its_team() {
    let (mut game, mut eng) = server(&["info_player_start"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    join(&mut game, &mut eng, 1, 1);
    if let Some(v) = eng.ent_mut(1) {
        v.deadflag = DEAD_DEAD as u8;
    }
    eng.sent.clear();
    assert!(game.client_command(&mut eng, 1, "jointeam 2"));
    let only_once = game.ids.get(Msg::TextMsg);
    assert_eq!(
        eng.sent[0],
        (
            MsgDest::One(1),
            only_once,
            text(HUD_PRINTCENTER, &["#Only_1_Team_Change"]),
        )
    );
    assert_eq!(game.players[&1].team, Some(Team::Terrorist));
}

/// joinclass 7 picks one of the four terrorist models at random; joinclass 2 as a terrorist is the
/// leet model (HandleMenu_ChooseAppearance).
#[test]
fn joinclass_picks_a_random_model_and_joinclass_2_is_leet() {
    let (mut game, mut eng) = server(&["info_player_start"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    put_in(&mut game, &mut eng, 1, "tester");
    assert!(game.client_command(&mut eng, 1, "jointeam 1"));
    assert!(game.client_command(&mut eng, 1, "joinclass 7"));
    assert!(matches!(
        game.players[&1].model,
        ModelName::Terror | ModelName::Leet | ModelName::Arctic | ModelName::Guerilla
    ));
    assert_eq!(
        eng.ent(1).map(|v| v.model.as_str()),
        Some("models/player/terror/terror.mdl")
    );
    put_in(&mut game, &mut eng, 2, "other");
    assert!(game.client_command(&mut eng, 2, "jointeam 1"));
    assert!(game.client_command(&mut eng, 2, "joinclass 2"));
    assert_eq!(game.players[&2].model, ModelName::Leet);
}

/// A bomb map that has started, with the T (client 4) having planted a bomb with a `timer`
/// second fuse at 10.0, far from the players. The CT (client 1) stands on the ground, with a
/// defuse kit if `kit` is set.
fn bomb_match(timer: i32, kit: bool) -> (Game, Double, u16) {
    let (mut game, mut eng) = started_match(&["info_player_start", "func_bomb_target"], &[]);
    if let Some(v) = eng.ent_mut(1) {
        v.flags |= crate::player::FL_ONGROUND;
    }
    game.players.get_mut(&1).expect("the CT").has_defuser = kit;
    eng.set_time(10.0);
    // Inside the world (IsInWorld) and far from the players at the origin.
    let origin = [3000.0, 0.0, 0.0];
    let bomb = crate::bomb::shoot_satchel_charge(
        &mut game.state,
        &mut eng,
        4,
        origin,
        [0.0; 3],
        timer,
        None,
        &Default::default(),
    )
    .expect("a bomb entity");
    (game, eng, bomb)
}

/// The CT (client 1) uses the bomb at `t`, and the bomb thinks at `t`. Returns what was sent.
fn use_and_think(
    game: &mut Game,
    eng: &mut Double,
    t: f32,
    bomb: u16,
) -> Vec<(MsgDest, u8, Vec<u8>)> {
    eng.set_time(t);
    eng.sent.clear();
    let mut actors = crate::actors::Actors {
        players: &mut game.players,
        rules: &mut game.rules,
        ids: &game.ids,
        hooks: crate::combat_of(&mut game.combat_hooks),
    };
    // What the use key does with the bomb in front of the player (PlayerUse).
    let press = crate::kind::UseType::Set(1.0);
    crate::fire::use_entity(
        &mut game.state,
        &mut actors,
        eng,
        bomb,
        Some(1),
        Some(1),
        press,
    );
    game.think(eng, bomb);
    eng.sent.clone()
}

/// The bomb thinks at `t` without a use. Returns what was sent.
fn think_at(game: &mut Game, eng: &mut Double, t: f32, bomb: u16) -> Vec<(MsgDest, u8, Vec<u8>)> {
    eng.set_time(t);
    eng.sent.clear();
    game.think(eng, bomb);
    eng.sent.clone()
}

/// Holding Use from 10.0 in quarter-second steps up to `until` (exclusive).
fn hold_use_until(game: &mut Game, eng: &mut Double, bomb: u16, until: f32) {
    let steps = ((until - 10.0) / 0.25) as i32;
    for step in 0..steps {
        use_and_think(game, eng, 10.0 + 0.25 * step as f32, bomb);
    }
}

/// A CT without a defuse kit holds Use for the 10 s of DefuseBombStart, and the bomb is defused at
/// the count-down (C4Think). The defuse announces #Bomb_Defused, and the CTs win the round and
/// their bomb money (3250).
#[test]
fn a_ct_holding_use_without_a_kit_defuses_the_bomb_in_ten_seconds() {
    let (mut game, mut eng, bomb) = bomb_match(35, false);
    let sent = use_and_think(&mut game, &mut eng, 10.0, bomb);
    let prompt = text(HUD_PRINTCENTER, &["#Defusing_Bomb_Without_Defuse_Kit"]);
    assert!(sent.iter().any(|(d, k, b)| {
        *d == MsgDest::One(1) && *k == game.ids.get(Msg::TextMsg) && *b == prompt
    }));
    assert!(sent.iter().any(|(d, k, b)| {
        *d == MsgDest::One(1) && *k == game.ids.get(Msg::BarTime) && *b == 10i16.to_le_bytes()
    }));

    hold_use_until(&mut game, &mut eng, bomb, 20.0);
    assert!(
        game.state.grenades.contains_key(&bomb),
        "still defusing at 19.75"
    );

    let sent = think_at(&mut game, &mut eng, 20.0, bomb);
    assert!(
        eng.marked_for_removal(bomb),
        "the bomb is marked for removal"
    );
    assert!(sent.iter().any(|(_, k, b)| {
        *k == game.ids.get(Msg::TextMsg) && *b == text(HUD_PRINTCENTER, &["#Bomb_Defused"])
    }));
    let audio = |name: &str| {
        [
            &[0u8][..],
            b"%!MRAD_",
            name.as_bytes(),
            b"\0",
            &100i16.to_le_bytes(),
        ]
        .concat()
    };
    assert_eq!(
        of_kind(&game, &sent, Msg::SendAudio),
        vec![audio("ctwin"), audio("BOMBDEF")],
        "with mp_old_bomb_defused_sound 1 (the default) BOMBDEF follows ctwin (mp:1299-1304)"
    );
    assert_eq!(game.rules.account_ct, 3250, "the CTs' bomb money");
    assert_eq!(game.rules.account_t, 800, "the Terrorists' planted money");
}

/// With a defuse kit the count-down is 5 s and the progress bar shows 5.
#[test]
fn a_defuse_kit_makes_the_defuse_take_five_seconds() {
    let (mut game, mut eng, bomb) = bomb_match(35, true);
    let sent = use_and_think(&mut game, &mut eng, 10.0, bomb);
    let prompt = text(HUD_PRINTCENTER, &["#Defusing_Bomb_With_Defuse_Kit"]);
    assert!(sent.iter().any(|(d, k, b)| {
        *d == MsgDest::One(1) && *k == game.ids.get(Msg::TextMsg) && *b == prompt
    }));
    assert!(sent.iter().any(|(d, k, b)| {
        *d == MsgDest::One(1) && *k == game.ids.get(Msg::BarTime) && *b == 5i16.to_le_bytes()
    }));

    hold_use_until(&mut game, &mut eng, bomb, 15.0);
    assert!(
        game.state.grenades.contains_key(&bomb),
        "still defusing at 14.75"
    );
    let sent = think_at(&mut game, &mut eng, 15.0, bomb);
    assert!(eng.marked_for_removal(bomb));
    assert!(sent.iter().any(|(_, k, b)| {
        *k == game.ids.get(Msg::TextMsg) && *b == text(HUD_PRINTCENTER, &["#Bomb_Defused"])
    }));
}

/// A defuse that the CT stops (no Use within the 0.5 s of NEXT_DEFUSE_TIME) is cancelled: the
/// progress bar clears (BarTime 0), and the bomb stays.
#[test]
fn letting_go_of_use_cancels_the_defuse() {
    let (mut game, mut eng, bomb) = bomb_match(35, false);
    use_and_think(&mut game, &mut eng, 10.0, bomb);

    let sent = think_at(&mut game, &mut eng, 10.6, bomb);
    assert!(sent.iter().any(|(d, k, b)| {
        *d == MsgDest::One(1) && *k == game.ids.get(Msg::BarTime) && *b == 0i16.to_le_bytes()
    }));
    assert!(
        game.state.grenades.contains_key(&bomb),
        "the bomb is still planted"
    );
    assert!(!game.state.grenades[&bomb]
        .c4
        .is_some_and(|c| c.start_defuse));
    assert!(!game.players[&1].is_defusing);
    assert!(!sent
        .iter()
        .any(|(_, k, _)| *k == game.ids.get(Msg::TextMsg)));
}

/// A bomb that blows (C4Think, then Detonate2) tells the round it was bombed: #Target_Bombed to
/// everyone, the Terrorists win, and they get the 3500 target money.
#[test]
fn a_bomb_that_blows_gives_the_terrorists_the_round_and_the_target_money() {
    let (mut game, mut eng, bomb) = bomb_match(35, false);
    think_at(&mut game, &mut eng, 45.0, bomb);
    assert!(
        game.state.grenades.contains_key(&bomb),
        "the blow waits for Detonate2"
    );
    let sent = think_at(&mut game, &mut eng, 45.1, bomb);
    assert!(sent.iter().any(|(_, k, b)| {
        *k == game.ids.get(Msg::TextMsg) && *b == text(4, &["#Target_Bombed"])
    }));
    assert!(sent.iter().any(|(_, k, b)| {
        *k == game.ids.get(Msg::TeamScore) && *b == team_score("TERRORIST", 1)
    }));
    assert_eq!(game.rules.account_t, 3500, "the Terrorists' target money");
}

/// The round's C4 goes to the first living Terrorist at the round start (GiveC4): the bomb is in
/// his hands with the body 1, and the CT has none.
#[test]
fn the_round_start_gives_the_c4_to_the_first_terrorist() {
    let (game, eng) = started_match(&["info_player_start", "func_bomb_target"], &[]);
    assert!(game.players[&4].has_c4);
    assert_eq!(eng.ent(4).map(|v| v.body), Some(1));
    assert!(!game.players[&1].has_c4);
}

/// A carrier who dies drops the C4 in a weaponbox: the other living Terrorists get
/// "#Game_bomb_drop" and BombDrop with BOMB_FLAG_DROPPED at the body.
#[test]
fn a_dead_carrier_drops_the_c4_for_the_terrorists() {
    let (mut game, mut eng) = started_match(&["info_player_start", "func_bomb_target"], &[]);
    join(&mut game, &mut eng, 5, 1);
    eng.sent.clear();
    game.client_kill(&mut eng, 4);
    assert!(!game.players[&4].has_c4);
    assert!(game.rules.bomb_dropped);
    assert_eq!(game.state.weaponboxes.len(), 1);
    let drops = of_kind(&game, &eng.sent, Msg::BombDrop);
    assert_eq!(drops.len(), 1);
    assert_eq!(drops[0].last(), Some(&0));
    assert!(eng.sent.iter().any(|(dest, _, body)| {
        *dest == MsgDest::One(5) && String::from_utf8_lossy(body).contains("#Game_bomb_drop")
    }));
}

/// The next round takes the C4 of a carrier who lived: no weaponbox, no drop message, and the
/// round's new C4 is the only one.
#[test]
fn the_next_round_takes_the_c4_of_a_living_carrier() {
    let (mut game, mut eng) = started_match(&["info_player_start", "func_bomb_target"], &[]);
    let old =
        crate::weapons::select::get_item_by_name(&game.state, &eng, &game.players[&4], "weapon_c4")
            .expect("the first C4");
    join(&mut game, &mut eng, 5, 1);
    eng.sent.clear();
    game.rules.restart_round_time = 20.0;
    frame(&mut game, &mut eng, 20.0);
    assert!(of_kind(&game, &eng.sent, Msg::BombDrop).is_empty());
    assert!(game.state.weaponboxes.is_empty());
    assert!(!game.rules.bomb_dropped);
    let carriers = game.players.values().filter(|p| p.has_c4).count();
    assert_eq!(carriers, 1);
    assert!(!game.players[&4].has_c4, "it is the next Terrorist's turn");
    assert_eq!(eng.ent(4).map(|v| v.body), Some(0));
    frame(&mut game, &mut eng, 20.2);
    game.think(&mut eng, old);
    assert!(eng.removed.contains(&old) || eng.marked_for_removal(old));
}

/// `game_entity_restart` is fired for each player who is put into the new round, after the map was
/// cleaned. The wall is on after its restart, which fires it once, and each player fires it once
/// more.
#[test]
fn each_respawned_player_fires_game_entity_restart_on_a_clean_map() {
    let (mut game, mut eng) = started_match(&["info_player_start"], &[]);
    for (key, value) in [
        ("classname", "func_wall_toggle"),
        ("targetname", "game_entity_restart"),
    ] {
        game.key_value(&mut eng, 20, key, value);
    }
    game.spawn(&mut eng, 20);
    for (players, on) in [(2, false), (3, true)] {
        if players == 3 {
            join(&mut game, &mut eng, 5, 1);
        }
        let t = 10.0 * players as f32;
        game.rules.restart_round_time = t;
        frame(&mut game, &mut eng, t);
        let solid = eng.ent(20).expect("the wall").solid;
        assert_eq!(solid != crate::consts::SOLID_NOT, on, "{players} players");
    }
}

/// `game_round_start` is fired once, at the end of each new round: the wall is on after its
/// restart, and the fire turns it off.
#[test]
fn a_new_round_fires_game_round_start_on_the_clean_map() {
    let (mut game, mut eng) = started_match(&["info_player_start"], &[]);
    for (key, value) in [
        ("classname", "func_wall_toggle"),
        ("targetname", "game_round_start"),
    ] {
        game.key_value(&mut eng, 20, key, value);
    }
    game.spawn(&mut eng, 20);
    for t in [20.0, 30.0] {
        game.rules.restart_round_time = t;
        frame(&mut game, &mut eng, t);
        let solid = eng.ent(20).expect("the wall").solid;
        assert_eq!(solid, crate::consts::SOLID_NOT, "the round at {t}");
    }
}

/// GetPlayerSpawnSpot: one Counter-Terrorist spawns in each new round, and his spawn point turns
/// the wall off.
#[test]
fn a_spawn_point_fires_its_target_when_a_player_spawns_there() {
    let (mut game, mut eng) = started_match(&[], &[]);
    for (key, value) in [("classname", "func_wall_toggle"), ("targetname", "spot")] {
        game.key_value(&mut eng, 20, key, value);
    }
    game.spawn(&mut eng, 20);
    for (t, target, solid) in [
        (20.0, "", crate::consts::SOLID_BSP),
        (30.0, "spot", crate::consts::SOLID_NOT),
    ] {
        // The starts that `server` makes.
        for start in 12..16 {
            eng.ent_mut(start).expect("a spawn point").target = target.to_string();
        }
        game.rules.restart_round_time = t;
        frame(&mut game, &mut eng, t);
        assert_eq!(
            eng.ent(20).expect("the wall").solid,
            solid,
            "the round at {t}"
        );
    }
}

/// Spawn: the armor of the last life goes before the spawn point fires, so the armor its target
/// gives stays.
#[test]
fn the_armor_that_a_spawn_point_gives_stays() {
    let (mut game, mut eng) = started_match(&[], &[]);
    // The armor drops to this floor.
    eng.walls
        .push(([-4096.0, -4096.0, -16.0], [4096.0, 4096.0, 0.0]));
    // The engine names the edict before the game spawns it; the Double does not.
    eng.ent_mut(20).expect("an edict").classname = "game_player_equip".to_string();
    for (key, value) in [
        ("classname", "game_player_equip"),
        ("targetname", "spot"),
        ("spawnflags", "1"),
        ("item_assaultsuit", "1"),
    ] {
        game.key_value(&mut eng, 20, key, value);
    }
    game.spawn(&mut eng, 20);
    for start in 12..16 {
        eng.ent_mut(start).expect("a spawn point").target = "spot".to_string();
    }
    game.players.get_mut(&1).expect("a player").not_killed = false;
    game.rules.restart_round_time = 20.0;
    frame(&mut game, &mut eng, 20.0);
    assert_eq!(eng.ent(1).expect("a player").armorvalue, 100.0);
    assert_eq!(game.players[&1].kevlar, ArmorType::VestHelm);
}

/// PlayerSpawn: a new round spawns everyone who has a team, but a player who still picks his
/// appearance gets no equipment.
#[test]
fn a_new_round_equips_nobody_who_is_not_in_the_game_yet() {
    let (mut game, mut eng) = started_match(&["info_player_start"], &[]);
    game.client_put_in_server(&mut eng, 5);
    game.player_pre_think(&mut eng, 5);
    game.player_pre_think(&mut eng, 5);
    assert!(game.client_command(&mut eng, 5, "jointeam 2"));
    game.rules.restart_round_time = 20.0;
    frame(&mut game, &mut eng, 20.0);
    let weapons = |ent| eng.ent(ent).expect("a player").weapons;
    assert_ne!(weapons(1), 0, "the player in the game");
    assert_eq!(weapons(5), 0, "the player who has no appearance yet");
}

/// The game additions: the end of a round fires `game_round_end`, here the one `endround CT` ends.
#[test]
fn the_end_of_a_round_fires_game_round_end() {
    let (mut game, mut eng) = started_match(&["info_player_start"], &[]);
    for (key, value) in [
        ("classname", "func_wall_toggle"),
        ("targetname", "game_round_end"),
    ] {
        game.key_value(&mut eng, 20, key, value);
    }
    game.spawn(&mut eng, 20);
    assert_ne!(
        eng.ent(20).expect("the wall").solid,
        crate::consts::SOLID_NOT
    );
    assert!(game.console_command(&mut eng, &["endround", "CT"]));
    assert_eq!(
        eng.ent(20).expect("the wall").solid,
        crate::consts::SOLID_NOT
    );
}

/// The game additions: the CTs win once they rescued mp_hostages_rescued_ratio of the hostages,
/// even with one still alive.
#[test]
fn the_cts_win_at_the_rescued_ratio_with_a_hostage_left() {
    for (ratio, rescued, won) in [("0.5", 1, true), ("1.0", 1, false), ("1.0", 2, true)] {
        let (mut game, mut eng) = started_match(&["info_player_start"], &[]);
        eng.cvar_set_float(
            CvarRef::Name("mp_hostages_rescued_ratio"),
            ratio.parse().unwrap(),
        );
        for e in [20, 21] {
            game.key_value(&mut eng, e, "classname", "hostage_entity");
            game.spawn(&mut eng, e);
        }
        game.rules.hostages_rescued = rescued;
        check(&mut game, &mut eng, 5.0);
        assert_eq!(
            game.rules.win_status == WinStatus::Cts,
            won,
            "ratio {ratio}, {rescued} rescued"
        );
    }
}

/// A living Terrorist who touches the dropped C4 takes it, every other living Terrorist is told,
/// and a CT who touches it does not (the touch does nothing for him).
#[test]
fn a_terrorist_picks_up_the_dropped_c4_and_a_ct_does_not() {
    let (mut game, mut eng) = started_match(&["info_player_start", "func_bomb_target"], &[]);
    join(&mut game, &mut eng, 5, 1);
    game.client_kill(&mut eng, 4);
    let bx = *game
        .state
        .weaponboxes
        .keys()
        .next()
        .expect("the dropped bomb's box");
    if let Some(v) = eng.ent_mut(bx) {
        v.flags |= crate::player::FL_ONGROUND;
    }
    eng.sent.clear();
    crate::weaponbox::touch(
        &mut game.state,
        &mut eng,
        &game.ids,
        &mut game.rules,
        &mut game.players,
        bx,
        1,
        &Default::default(),
    );
    assert!(!game.players[&1].has_c4);
    assert!(of_kind(&game, &eng.sent, Msg::BombPickup).is_empty());
    crate::weaponbox::touch(
        &mut game.state,
        &mut eng,
        &game.ids,
        &mut game.rules,
        &mut game.players,
        bx,
        5,
        &Default::default(),
    );
    assert!(game.players[&5].has_c4);
    assert!(!game.rules.bomb_dropped);
    assert!(!of_kind(&game, &eng.sent, Msg::BombPickup).is_empty());
}

/// The clients 1 and 4, both CTs, on a map with one spawn spot each, joined and spawned.
fn two_cts() -> (Game, Double) {
    let (mut game, mut eng) = server(&["info_player_start"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    join(&mut game, &mut eng, 1, 2);
    join(&mut game, &mut eng, 4, 2);
    eng.sent.clear();
    (game, eng)
}

/// OLD_CheckBombTarget: on a map with no func_bomb_target, a player within 256 units of an
/// info_bomb_target gets SIGNAL_BOMB (the implied bomb target), and it clears when the player is
/// 1000 units away. Called from HandleSignals.
#[test]
fn an_info_bomb_target_alone_is_the_implied_bomb_target_for_a_terrorist() {
    let (mut game, mut eng) = server(&["info_bomb_target"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    join(&mut game, &mut eng, 4, 1);
    assert!(!game.rules.map_has_bomb_zone(), "no func_bomb_target");

    // The spot is at the origin and the spawn at 64 64 64: 110 units, inside the 256.
    eng.set_time(2.0);
    game.player_pre_think(&mut eng, 4);
    assert_ne!(
        game.players[&4].signals.get_state() & SIGNAL_BOMB,
        0,
        "the implied zone signals the terrorist"
    );

    if let Some(v) = eng.ent_mut(2) {
        v.origin = [1000.0, 0.0, 0.0];
    }
    // HandleSignals runs on its own cadence, so the later think is due a few seconds on.
    eng.set_time(10.0);
    game.player_pre_think(&mut eng, 4);
    assert_eq!(game.players[&4].signals.get_state() & SIGNAL_BOMB, 0);
}

/// A weapon_c4 with detonatedelay 20 keeps the 20 as its speed. The plant that copies it over the
/// round's C4 timer is not run by this test, so the blow at 20 s is not covered here.
#[test]
fn a_detonatedelay_on_a_weapon_c4_is_kept_on_the_entity() {
    let (mut game, mut eng) = server(&[], &[], 1.0);
    let timer = game.rules.c4_timer;
    let item = eng.create_entity().expect("an entity");
    game.key_value(&mut eng, item, "classname", "weapon_c4");
    game.key_value(&mut eng, item, "detonatedelay", "20");
    game.spawn(&mut eng, item);
    assert_eq!(eng.ent(item).expect("the c4").speed, 20.0);
    assert_eq!(
        game.rules.c4_timer, timer,
        "the spawn does not touch the timer"
    );
}

/// A player joining while the bomb lies dropped is sent the BombDrop of the C4 on the ground, to
/// that player only, with the dropped flag.
#[test]
fn a_player_joining_while_the_bomb_is_dropped_is_sent_the_bomb_drop() {
    let (mut game, mut eng) = server(&["weapon_c4"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    game.rules.bomb_dropped = true;

    game.client_put_in_server(&mut eng, 1);
    eng.sent.clear();
    game.player_pre_think(&mut eng, 1);
    let drops: Vec<(MsgDest, Vec<u8>)> = eng
        .sent
        .iter()
        .filter(|(_, k, _)| *k == game.ids.get(Msg::BombDrop))
        .map(|(d, _, b)| (*d, b.clone()))
        .collect();
    assert_eq!(drops.len(), 1, "one BombDrop");
    assert_eq!(drops[0].0, MsgDest::One(1), "to the joiner");
    assert_eq!(drops[0].1.last(), Some(&BOMB_FLAG_DROPPED));
}

/// A CT with a defuse kit who dies leaves an item_thighpack where he died (SpawnDefuser). Another
/// CT who touches it takes the defuser: the defuser's icon is shown, the "#Got_defuser" centre
/// print goes out, and the kit is removed.
#[test]
fn a_dead_defuser_leaves_a_kit_that_another_ct_takes() {
    let (mut game, mut eng) = two_cts();
    game.players.get_mut(&1).expect("the CT").has_defuser = true;
    let origin = eng.ent(1).expect("the defuser").origin;
    // The kit drops to this floor (DROP_TO_FLOOR).
    eng.walls
        .push(([-500.0, -500.0, -20.0], [500.0, 500.0, 0.0]));

    game.client_kill(&mut eng, 1);
    assert!(!game.players[&1].has_defuser);
    let kits: Vec<u16> = game
        .state
        .kept()
        .into_iter()
        .filter(|&e| game.state.kind(e) == Some(Kind::Item))
        .collect();
    assert_eq!(kits.len(), 1, "one kit lies where the defuser died");
    let kit = kits[0];
    assert_eq!(
        eng.ent(kit).expect("the kit").origin,
        [origin[0], origin[1], 0.0]
    );

    eng.sent.clear();
    game.touch(&mut eng, kit, 4);
    assert!(game.players[&4].has_defuser, "the CT takes the kit");
    assert!(eng.marked_for_removal(kit), "the kit is marked for removal");
    let icon = eng.sent.iter().any(|(d, k, b)| {
        *d == MsgDest::One(4)
            && *k == game.ids.get(Msg::StatusIcon)
            && b.windows(b"defuser".len()).any(|w| w == b"defuser")
    });
    assert!(icon, "the defuser icon is shown to the taker");
    let got = text(HUD_PRINTCENTER, &["#Got_defuser"]);
    assert!(eng.sent.iter().any(|(d, k, b)| {
        *d == MsgDest::One(4) && *k == game.ids.get(Msg::TextMsg) && *b == got
    }));
}

/// The last Terrorist dies after the bomb is planted, and the round does not end: the extermination
/// check waits for the bomb (the original m_bIsC4).
#[test]
fn the_last_terrorist_dying_after_the_plant_does_not_end_the_round() {
    let (mut game, mut eng, bomb) = bomb_match(35, false);
    game.rules.look_for_bomb(&game.state);

    eng.sent.clear();
    game.client_kill(&mut eng, 4);
    let round_end = [
        text(HUD_PRINTCENTER, &["#Terrorists_Win"]),
        text(HUD_PRINTCENTER, &["#CTs_Win"]),
    ];
    assert!(!eng
        .sent
        .iter()
        .any(|(_, k, b)| *k == game.ids.get(Msg::TextMsg) && round_end.contains(b)));
    assert!(
        game.state.grenades.contains_key(&bomb),
        "the bomb stays planted"
    );
}

/// A server on de_dust whose mapcycle lists cs_office then de_dust, with the given cvars. The
/// first change goes to the head of the cycle, cs_office (next_item starts at the head).
fn cycle_server(cvars: &[(&str, &str)], t: f32) -> (Game, Double) {
    let mut all = vec![("mapcyclefile", "mapcycle.txt")];
    all.extend_from_slice(cvars);
    let (game, mut eng) = server(&[], &all, t);
    eng.map = "de_dust".to_string();
    eng.valid_maps = vec!["de_dust".to_string(), "cs_office".to_string()];
    eng.files
        .insert("mapcycle.txt".to_string(), b"cs_office\nde_dust\n".to_vec());
    (game, eng)
}

/// The number of messages of one raw kind, such as SVC_INTERMISSION, which has no `Msg` id.
fn raw_kind(sent: &[(MsgDest, u8, Vec<u8>)], kind: u8) -> usize {
    sent.iter().filter(|(_, k, _)| *k == kind).count()
}

/// mp_timelimit 1 ends the match at 60 s: CheckTimeLimit runs GoToIntermission,
/// which sends SVC_INTERMISSION to everyone. The chattime of 10 s has passed at 70 s, and with no
/// human in the game ChangeLevel runs then (CheckGameOver), and it names the next map
/// of the cycle.
#[test]
fn mp_timelimit_1_ends_the_match_at_60_seconds_and_changes_to_the_next_map() {
    let (mut game, mut eng) = cycle_server(&[("mp_timelimit", "1")], 0.0);
    assert_eq!(
        raw_kind(&frame(&mut game, &mut eng, 59.9), SVC_INTERMISSION),
        0
    );

    let sent = frame(&mut game, &mut eng, 60.0);
    assert_eq!(raw_kind(&sent, SVC_INTERMISSION), 1, "{sent:?}");
    assert!(game.rules.is_game_over());

    assert_eq!(
        raw_kind(&frame(&mut game, &mut eng, 70.0), SVC_INTERMISSION),
        0
    );
    assert!(eng.level_changes.is_empty());

    frame(&mut game, &mut eng, 70.5);
    assert_eq!(eng.level_changes, vec![("cs_office".to_string(), None)]);
}

/// mp_fraglimit 3 ends the match when a player has three frags, and mp_fragsleft is what the leader
/// still needs (CheckFragLimit).
#[test]
fn mp_fraglimit_ends_the_match_and_mp_fragsleft_counts_down() {
    let (mut game, mut eng) = cycle_server(&[], 0.0);
    eng.cvar_set_string(CvarRef::Name("mp_fraglimit"), "3");
    for (ent, team) in [(4, 1), (5, 2)] {
        join(&mut game, &mut eng, ent, team);
    }
    frame(&mut game, &mut eng, 1.0);
    assert_eq!(eng.cvar_get_string(CvarRef::Name("mp_fragsleft")), "3");

    eng.ent_mut(4).expect("a player").frags = 1.0;
    eng.ent_mut(5).expect("a player").frags = 2.0;
    frame(&mut game, &mut eng, 2.0);
    assert_eq!(eng.cvar_get_string(CvarRef::Name("mp_fragsleft")), "1");
    assert!(!game.rules.is_game_over());

    eng.ent_mut(5).expect("a player").frags = 3.0;
    let sent = frame(&mut game, &mut eng, 3.0);
    assert_eq!(raw_kind(&sent, SVC_INTERMISSION), 1, "{sent:?}");
    assert!(game.rules.is_game_over());
}

/// mp_timeleft is the time to the end of the match as MM:SS (CheckTimeLimit).
#[test]
fn mp_timeleft_is_minutes_and_seconds() {
    let (mut game, mut eng) = cycle_server(&[("mp_timelimit", "2")], 0.0);
    frame(&mut game, &mut eng, 50.5);
    assert_eq!(eng.cvar_get_string(CvarRef::Name("mp_timeleft")), "01:09");
}

/// The game's library stays loaded over a map change, so the cycle goes on from its place:
/// the second change of a three-map cycle is its second map, not its first again.
#[test]
fn the_map_cycle_goes_on_in_the_game_of_the_next_map() {
    let (mut game, mut eng) = cycle_server(&[("mp_timelimit", "1")], 0.0);
    eng.valid_maps.push("cs_italy".to_string());
    eng.files.insert(
        "mapcycle.txt".to_string(),
        b"cs_office\ncs_italy\nde_dust\n".to_vec(),
    );
    frame(&mut game, &mut eng, 60.0);
    frame(&mut game, &mut eng, 70.5);

    let mut next = game.for_next_map(true);
    eng.map = "cs_office".to_string();
    eng.set_time(0.0);
    next.key_value(&mut eng, 1, "classname", "worldspawn");
    next.spawn(&mut eng, 1);
    next.server_activate(&mut eng, 8);
    let sent = frame(&mut next, &mut eng, 60.0);
    assert!(of_kind(&next, &sent, Msg::ForceCam).is_empty(), "{sent:?}");
    frame(&mut next, &mut eng, 70.5);
    let changes: Vec<&str> = eng.level_changes.iter().map(|(m, _)| m.as_str()).collect();
    assert_eq!(changes, ["cs_office", "cs_italy"]);
}

/// The time limit's console line, GoToIntermission's two `Team... scored` log lines
/// (UTIL_LogPrintf, an at_logged ALERT), then ChangeLevel's CHANGE LEVEL, PLAYER COUNT and RULES
/// lines for a cycle item with a maxplayers bound and a rule.
#[test]
fn the_end_of_the_match_logs_the_team_scores_and_the_level_change() {
    let (mut game, mut eng) = cycle_server(&[("mp_timelimit", "1")], 0.0);
    eng.files.insert(
        "mapcycle.txt".to_string(),
        b"cs_office \"maxplayers\\8\\mp_friendlyfire\\1\"\nde_dust\n".to_vec(),
    );
    game.rules.ct_wins = 3;
    game.rules.t_wins = 2;
    frame(&mut game, &mut eng, 60.0);
    assert_eq!(
        eng.alerts,
        [
            (
                AlertType::Console,
                "Changing maps because time limit has been met\n".to_string()
            ),
            (
                AlertType::Logged,
                "Team \"CT\" scored \"3\" with \"0\" players\n".to_string()
            ),
            (
                AlertType::Logged,
                "Team \"TERRORIST\" scored \"2\" with \"0\" players\n".to_string()
            ),
        ]
    );
    eng.alerts.clear();
    frame(&mut game, &mut eng, 70.5);
    assert_eq!(eng.level_changes, vec![("cs_office".to_string(), None)]);
    assert_eq!(eng.server_cmds, ["mp_friendlyfire 1\n"]);
    assert_eq!(
        eng.alerts,
        [
            (AlertType::Console, "CHANGE LEVEL: cs_office\n".to_string()),
            (
                AlertType::Console,
                "PLAYER COUNT:  min 0 max 8 current 0\n".to_string()
            ),
            (
                AlertType::Console,
                "RULES:  \\mp_friendlyfire\\1\n".to_string()
            ),
        ]
    );
}

/// mp_maxrounds 2 ends the match once two rounds have been played: CheckMaxRounds. Each restart
/// counts a round, so the match ends at the frame after the second restart.
#[test]
fn mp_maxrounds_2_ends_the_match_after_two_rounds() {
    let (mut game, mut eng) = cycle_server(&[("mp_maxrounds", "2")], 0.0);
    game.rules.restart_round_time = 1.0;
    frame(&mut game, &mut eng, 1.0);
    game.rules.restart_round_time = 2.0;
    assert_eq!(
        raw_kind(&frame(&mut game, &mut eng, 2.0), SVC_INTERMISSION),
        0
    );
    assert!(!game.rules.is_game_over());

    let sent = frame(&mut game, &mut eng, 3.0);
    assert_eq!(raw_kind(&sent, SVC_INTERMISSION), 1, "{sent:?}");
}

/// mp_winlimit 1 ends the match when a team has one round and leads by mp_windifference
/// (CheckWinLimit).
#[test]
fn mp_winlimit_1_ends_the_match_when_a_team_has_one_win() {
    let (mut game, mut eng) = cycle_server(&[("mp_winlimit", "1")], 0.0);
    game.rules.ct_wins = 1;
    let sent = frame(&mut game, &mut eng, 1.0);
    assert_eq!(raw_kind(&sent, SVC_INTERMISSION), 1, "{sent:?}");
    assert!(game.rules.is_game_over());
}

/// A button pressed in the intermission ends the wait, but only once the chattime is over:
/// PlayerThink sets m_iEndIntermissionButtonHit, and CheckGameOver changes the level when that flag
/// is set after the chattime. With a human still in the game and no press, the wait runs to 120 s
///.
#[test]
fn a_button_in_the_intermission_ends_it_only_after_the_chattime() {
    let (mut game, mut eng) = cycle_server(&[("mp_timelimit", "1")], 0.0);
    frame(&mut game, &mut eng, 1.0);
    join(&mut game, &mut eng, 1, 2);
    frame(&mut game, &mut eng, 60.0);
    assert!(game.rules.is_game_over());

    // A press at 65 s is seen, but the chattime runs to 70 s.
    eng.ent_mut(1).expect("client 1").button = IN_ATTACK;
    eng.set_time(65.0);
    game.player_pre_think(&mut eng, 1);
    assert!(game.rules.end_intermission_button_hit);
    frame(&mut game, &mut eng, 69.0);
    assert!(eng.level_changes.is_empty());

    frame(&mut game, &mut eng, 71.0);
    assert_eq!(eng.level_changes, vec![("cs_office".to_string(), None)]);
}

/// During the intermission PreThink returns after PlayerThink, so a player who connects then never
/// runs JoiningThink: its joining state stays where PutInServer left it, while a player who
/// connects before the end moves on.
#[test]
fn the_intermission_holds_a_new_player_before_joining_think() {
    let (mut game, mut eng) = cycle_server(&[("mp_timelimit", "1")], 0.0);
    frame(&mut game, &mut eng, 1.0);
    game.client_put_in_server(&mut eng, 1);
    let start = game.players[&1].joining;
    game.player_pre_think(&mut eng, 1);
    assert_ne!(
        game.players[&1].joining, start,
        "JoiningThink runs before the end"
    );

    frame(&mut game, &mut eng, 60.0);
    assert!(game.rules.is_game_over());
    game.client_put_in_server(&mut eng, 2);
    let start = game.players[&2].joining;
    game.player_pre_think(&mut eng, 2);
    game.player_pre_think(&mut eng, 2);
    assert_eq!(game.players[&2].joining, start);
}

/// The lines the game logged (UTIL_LogPrintf, an at_logged ALERT), in order.
fn logged(eng: &Double) -> Vec<String> {
    eng.alerts
        .iter()
        .filter(|(kind, _)| *kind == AlertType::Logged)
        .map(|(_, line)| line.clone())
        .collect()
}

/// `join` for a client named `name` with the engine userid `userid`: the userinfo comes before
/// the connection, as the engine sends it.
fn named_join(game: &mut Game, eng: &mut Double, ent: u16, team: u8, name: &str, userid: i32) {
    eng.user_ids.insert(ent, userid);
    game.client_user_info_changed(eng, ent, &format!("\\name\\{name}\\"));
    join(game, eng, ent, team);
}

/// `started_match` with names: the CT is Ann (userid 2) and the T Bob (userid 3).
fn named_match() -> (Game, Double) {
    let (mut game, mut eng) = server(&["info_player_start"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    named_join(&mut game, &mut eng, 1, 2, "Ann", 2);
    named_join(&mut game, &mut eng, 4, 1, "Bob", 3);
    frame(&mut game, &mut eng, 4.0);
    (game, eng)
}

/// The round's log lines, from the joins to an sv_restart: the game commencing (and
/// EndRoundMessage's World line, with Round_End), Round_Start at the freeze end, the CTs' win and
/// the restart with the team scores.
#[test]
fn the_round_logs_its_start_its_end_and_the_team_scores() {
    let (mut game, mut eng) = named_match();
    let ann = "Ann<2><STEAM_ID_LAN>";
    let bob = "Bob<3><STEAM_ID_LAN>";
    let commencing = [
        format!("\"{ann}<>\" entered the game\n"),
        format!("\"{ann}<>\" joined team \"CT\"\n"),
        format!("\"{bob}<>\" entered the game\n"),
        format!("\"{bob}<>\" joined team \"TERRORIST\"\n"),
        "World triggered \"Game_Commencing\"\n".to_string(),
        "World triggered \"Game_Commencing\" (CT \"0\") (T \"0\")\n".to_string(),
        "World triggered \"Round_End\"\n".to_string(),
    ];
    assert_eq!(logged(&eng), commencing);

    eng.alerts.clear();
    frame(&mut game, &mut eng, 11.0);
    assert_eq!(logged(&eng), ["World triggered \"Round_Start\"\n"]);

    eng.alerts.clear();
    eng.set_time(12.0);
    game.client_kill(&mut eng, 4);
    check(&mut game, &mut eng, 12.0);
    assert_eq!(
        logged(&eng),
        [
            format!("\"{bob}<TERRORIST>\" committed suicide with \"world\"\n"),
            "Team \"CT\" triggered \"CTs_Win\" (CT \"1\") (T \"0\")\n".to_string(),
            "World triggered \"Round_End\"\n".to_string(),
        ]
    );

    eng.alerts.clear();
    eng.cvar_set_float(CvarRef::Name("sv_restart"), 1.0);
    frame(&mut game, &mut eng, 13.5);
    assert_eq!(
        logged(&eng),
        [
            "World triggered \"Restart_Round_(1_second)\"\n",
            "Team \"CT\" scored \"1\" with \"1\" players\n",
            "Team \"TERRORIST\" scored \"0\" with \"1\" players\n",
        ]
    );
}

/// A kill by a client logs the killer, the victim and the weapon. The line has no headshot field,
/// so a headshot logs the same bytes. mp_logdetail is 0, so the hit logs no "attacked" line
/// (LogAttack).
#[test]
fn a_kill_logs_the_killer_the_victim_and_the_weapon_without_the_headshot() {
    let (mut game, mut eng) = named_match();
    eng.set_time(12.0);
    eng.alerts.clear();
    game.players.get_mut(&4).expect("Bob").last_hit_group =
        crate::combat::trace_attack::HITGROUP_HEAD;
    let mut actors = crate::actors::Actors {
        players: &mut game.players,
        rules: &mut game.rules,
        ids: &game.ids,
        hooks: crate::combat_of(&mut game.combat_hooks),
    };
    crate::combat::damage::player_take_damage(
        &mut game.state,
        &mut actors,
        &mut eng,
        4,
        1,
        1,
        1000.0,
        crate::consts::DMG_BULLET,
    );
    assert_eq!(
        logged(&eng).first().map(String::as_str),
        Some("\"Ann<2><STEAM_ID_LAN><CT>\" killed \"Bob<3><STEAM_ID_LAN><TERRORIST>\" with \"usp\"\n")
    );
}

/// ClientKill logs a suicide with the weapon "world", as it passes no inflictor.
#[test]
fn client_kill_logs_a_suicide_with_world() {
    let (mut game, mut eng) = named_match();
    eng.set_time(12.0);
    eng.alerts.clear();
    game.client_kill(&mut eng, 1);
    assert_eq!(
        logged(&eng).first().map(String::as_str),
        Some("\"Ann<2><STEAM_ID_LAN><CT>\" committed suicide with \"world\"\n")
    );
}

/// ClientDisconnected logs the player who leaves with its team.
#[test]
fn a_disconnect_logs_the_player_with_its_team() {
    let (mut game, mut eng) = named_match();
    eng.alerts.clear();
    game.client_disconnect(&mut eng, 4);
    assert_eq!(
        logged(&eng).first().map(String::as_str),
        Some("\"Bob<3><STEAM_ID_LAN><TERRORIST>\" disconnected\n")
    );
}

/// ClientDisconnect: during the intermission a client leaves with no notice, no message and no log
/// line, and its edict is left as it was. Tinyhlds still drops its rows.
#[test]
fn a_disconnect_during_the_intermission_says_and_logs_nothing() {
    let (mut game, mut eng) = named_match();
    game.rules.game_over = true;
    let flags = eng.ent_mut(4).map(|v| v.flags);
    eng.sent.clear();
    eng.alerts.clear();
    game.client_disconnect(&mut eng, 4);
    assert!(eng.sent.is_empty(), "no message: {:?}", eng.sent);
    assert!(logged(&eng).is_empty(), "no log line: {:?}", logged(&eng));
    assert_eq!(
        eng.ent_mut(4).map(|v| v.flags),
        flags,
        "the edict is untouched"
    );
    assert!(!game.players.contains_key(&4));
    assert!(!game.names.contains_key(&4));
}

/// A killer that left during the intermission keeps FL_CLIENT and has no player. Its edict is
/// unbound and its name empty after SV_DropClient, so it logs as `<-1><>`, with no team.
#[test]
fn a_killer_that_left_during_the_intermission_logs_with_the_engine_identity() {
    let (mut game, mut eng) = named_match();
    game.rules.game_over = true;
    game.client_disconnect(&mut eng, 1);
    // SV_DropClient: the edict is unbound and the userinfo is empty.
    eng.user_ids.remove(&1);
    eng.infos.remove(&(1, "name".to_string()));
    eng.set_time(12.0);
    eng.alerts.clear();
    let mut actors = crate::actors::Actors {
        players: &mut game.players,
        rules: &mut game.rules,
        ids: &game.ids,
        hooks: crate::combat_of(&mut game.combat_hooks),
    };
    crate::combat::damage::player_take_damage(
        &mut game.state,
        &mut actors,
        &mut eng,
        4,
        1,
        1,
        1000.0,
        crate::consts::DMG_BULLET,
    );
    let line = logged(&eng).first().cloned().unwrap_or_default();
    assert!(
        line.starts_with("\"<-1><><>\" killed \"Bob<3><STEAM_ID_LAN><TERRORIST>\" with "),
        "{line:?}"
    );
}

/// ClientUserInfoChanged: the new name is cut to 31 bytes, `%` and `&` become spaces and a leading
/// `#` a `*`. The cut counts bytes, so it can keep the first byte of a character.
#[test]
fn a_name_change_cuts_the_name_after_31_bytes() {
    let (mut game, mut eng) = named_match();
    eng.key_sets.clear();
    let wanted = format!("#{}%\u{e9}tail", "a".repeat(28));
    game.client_user_info_changed(&mut eng, 1, &format!("\\name\\{wanted}\\"));
    let name = format!("*{} {}", "a".repeat(28), gs_proto::text::decode(b"\xc3"));
    let names: Vec<&str> = eng
        .key_sets
        .iter()
        .filter(|(ent, key, _)| *ent == 1 && key == "name")
        .map(|(_, _, value)| value.as_str())
        .collect();
    assert_eq!(names, [name.as_str()]);
    assert_eq!(game.players[&1].netname, name);
}

/// A team choice logs the old team, empty for a player who had none, and the new one. A living CT
/// who moves to T is killed first, so its suicide and the round end of the lone player come before
/// the join line.
#[test]
fn a_team_join_logs_the_old_and_the_new_team() {
    let (mut game, mut eng) = server(&["info_player_start"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    eng.user_ids.insert(1, 2);
    put_in(&mut game, &mut eng, 1, "Ann");
    eng.alerts.clear();
    assert!(game.client_command(&mut eng, 1, "jointeam 2"));
    assert_eq!(
        logged(&eng),
        ["\"Ann<2><STEAM_ID_LAN><>\" joined team \"CT\"\n"]
    );
    assert!(game.client_command(&mut eng, 1, "joinclass 1"));
    game.player_pre_think(&mut eng, 1);
    eng.alerts.clear();
    assert!(game.client_command(&mut eng, 1, "jointeam 1"));
    assert_eq!(
        logged(&eng),
        [
            "\"Ann<2><STEAM_ID_LAN><CT>\" committed suicide with \"world\"\n",
            "World triggered \"Round_Draw\" (CT \"0\") (T \"0\")\n",
            "World triggered \"Round_End\"\n",
            "\"Ann<2><STEAM_ID_LAN><CT>\" joined team \"TERRORIST\"\n",
        ]
    );
}

/// A defuse logs its start, with or without a kit, and the defuse, with the team always CT, then
/// the round's end.
#[test]
fn a_defuse_logs_its_start_and_the_defuse() {
    let (mut game, mut eng, bomb) = bomb_match(35, false);
    game.players.get_mut(&1).expect("the CT").netname = "Ann".to_string();
    eng.user_ids.insert(1, 2);
    eng.alerts.clear();
    use_and_think(&mut game, &mut eng, 10.0, bomb);
    assert_eq!(
        logged(&eng),
        ["\"Ann<2><STEAM_ID_LAN><CT>\" triggered \"Begin_Bomb_Defuse_Without_Kit\"\n"]
    );
    hold_use_until(&mut game, &mut eng, bomb, 20.0);
    eng.alerts.clear();
    think_at(&mut game, &mut eng, 20.0, bomb);
    assert_eq!(
        logged(&eng),
        [
            "\"Ann<2><STEAM_ID_LAN><CT>\" triggered \"Defused_The_Bomb\"\n",
            "Team \"CT\" triggered \"Bomb_Defused\" (CT \"1\") (T \"0\")\n",
            "World triggered \"Round_End\"\n",
        ]
    );
}

/// Four CTs (clients 1, 3, 5, 6) and one T (client 4) at the restarts, joined with
/// mp_limitteams 0 and then run with `cvars`. Client 3 has the highest userid, so it is the
/// last to have joined.
fn four_against_one(cvars: &[(&str, &str)]) -> (Game, Double) {
    let (mut game, mut eng) = server(&["info_player_start"], &[("mp_limitteams", "0")], 1.0);
    frame(&mut game, &mut eng, 1.0);
    for (ent, user_id, name) in [
        (1, 11, "ann"),
        (3, 15, "bob"),
        (5, 13, "cid"),
        (6, 12, "dee"),
        (4, 14, "eve"),
    ] {
        eng.user_ids.insert(ent, user_id);
        game.client_user_info_changed(&mut eng, ent, &format!("\\name\\{name}\\"));
        join(&mut game, &mut eng, ent, if ent == 4 { 1 } else { 2 });
    }
    for (name, value) in cvars {
        eng.cvar_set_string(CvarRef::Name(name), value);
    }
    (game, eng)
}

/// ProcessKickVote: two of the four CTs are not enough for mp_kickpercent 0.7, the third one is.
/// The kick runs at once, and the votes are cleared when the player has gone.
#[test]
fn a_vote_kicks_a_teammate_once_enough_of_the_team_agree() {
    let (mut game, mut eng) = four_against_one(&[("mp_kickpercent", "0.7")]);
    eng.executed.clear();
    let vote = |game: &mut Game, eng: &mut Double, ent, cmd: &str| {
        eng.sent.clear();
        game.client_command(eng, ent, cmd);
        of_kind(game, &eng.sent, Msg::TextMsg)
    };
    let cast = text(HUD_PRINTCONSOLE, &["#Game_vote_cast", "15"]);
    // eve is a Terrorist.
    assert_eq!(
        vote(&mut game, &mut eng, 1, "vote 14"),
        vec![text(HUD_PRINTCONSOLE, &["#Game_vote_players_on_your_team"])]
    );
    eng.set_time(5.0);
    assert_eq!(vote(&mut game, &mut eng, 1, "vote 15"), vec![cast.clone()]);
    eng.set_time(7.0);
    assert_eq!(
        vote(&mut game, &mut eng, 1, "vote 15"),
        vec![text(HUD_PRINTCONSOLE, &["#Wait_3_Seconds"])]
    );
    vote(&mut game, &mut eng, 5, "vote 15");
    assert_eq!(eng.executed, Vec::<String>::new(), "two votes of four");
    vote(&mut game, &mut eng, 6, "vote 15");
    assert_eq!(
        eng.executed,
        vec!["kick #15 \"You have been voted off.\"\n".to_string()]
    );
    eng.sent.clear();
    game.client_disconnect(&mut eng, 3);
    assert!(of_kind(&game, &eng.sent, Msg::TextMsg)
        .contains(&text(HUD_PRINTCENTER, &["#Game_kicked", ""])));
    assert!(game.players.values().all(|p| p.current_kick_vote == 0));
}

/// OnSpawnEquip.
#[test]
fn mp_free_armor_and_mp_defuser_allocation_equip_a_player_that_spawns() {
    let (mut game, mut eng) = server(
        &["info_player_start", "func_bomb_target"],
        &[("mp_free_armor", "2"), ("mp_defuser_allocation", "2")],
        1.0,
    );
    // The items drop to this floor.
    eng.walls
        .push(([-4096.0, -4096.0, -16.0], [4096.0, 4096.0, 0.0]));
    frame(&mut game, &mut eng, 1.0);
    join(&mut game, &mut eng, 1, 2);
    join(&mut game, &mut eng, 4, 1);
    let (ct, t) = (&game.players[&1], &game.players[&4]);
    assert_eq!((ct.has_defuser, t.has_defuser), (true, false));
    let vest = crate::player::ArmorType::VestHelm;
    assert_eq!((ct.kevlar, t.kevlar), (vest, vest));
}

/// PlayerRespawnThink.
#[test]
fn mp_forcerespawn_2_brings_a_dead_player_back_after_two_seconds() {
    let (mut game, mut eng) = started_match(&["info_player_start"], &[("mp_forcerespawn", "2")]);
    // It spawns without a look at the deathmatch global, which is 0 here as in training.
    assert!(!game.state.map_start_deathmatch);
    kill(&mut eng, 1);
    pre_think_at(&mut game, &mut eng, 40.0);
    pre_think_at(&mut game, &mut eng, 41.9);
    assert_eq!(eng.ent(1).map(|v| v.deadflag), Some(DEAD_DEAD as u8));
    pre_think_at(&mut game, &mut eng, 42.0);
    assert_eq!(eng.ent(1).map(|v| v.deadflag), Some(0));
}

/// Killed: the night vision goes off for the player that dies and for those who watch it in-eye.
#[test]
fn a_death_turns_the_night_vision_of_the_in_eye_observers_off() {
    let (mut game, mut eng) = four_against_one(&[]);
    if let Some(v) = eng.ent_mut(3) {
        v.iuser1 = crate::player::OBS_IN_EYE;
        v.iuser2 = 4;
    }
    for player in game.players.values_mut() {
        player.night_vision_on = true;
    }
    eng.sent.clear();
    game.client_kill(&mut eng, 4);
    let toggle = game.ids.get(Msg::NVGToggle);
    let mut sent = eng.sent.clone();
    sent.retain(|(_, kind, _)| *kind == toggle);
    let off = |ent| (MsgDest::One(ent), toggle, vec![0]);
    assert_eq!(sent, vec![off(4), off(3)]);
    let on = game.players.iter().filter(|(_, p)| p.night_vision_on);
    assert_eq!(on.map(|(&ent, _)| ent).collect::<Vec<_>>(), vec![1, 5, 6]);
}

/// Runs an sv_restart at `t` (the Think at `t` sets it up, the one at `t + 1` restarts) and
/// returns what the restart sent.
fn restart_at(game: &mut Game, eng: &mut Double, t: f32) -> Vec<(MsgDest, u8, Vec<u8>)> {
    eng.cvar_set_float(CvarRef::Name("sv_restart"), 1.0);
    frame(game, eng, t);
    let sent = frame(game, eng, t + 1.0);
    assert_eq!(
        game.rules.restart_round_time,
        0.0,
        "the restart ran at {}",
        t + 1.0
    );
    sent
}

/// BalanceTeams, from RestartRound: the first restart with the teams 4 v 1 warns;
/// the next one moves half the difference, one player, and it is the CT with the highest userid.
/// SwitchTeam gives it the terrorist counterpart of its model, sends TeamInfo and the auto join
/// notice, and logs the move. mp_limitteams is not read by BalanceTeams.
#[test]
fn balance_teams_moves_the_last_ct_to_join_at_the_next_restart() {
    let (mut game, mut eng) = four_against_one(&[("mp_limitteams", "1")]);
    let warning = text(HUD_PRINTCENTER, &["#Auto_Team_Balance_Next_Round"]);
    let sent = frame(&mut game, &mut eng, 4.0);
    assert!(of_kind(&game, &sent, Msg::TextMsg).contains(&warning));
    assert_eq!(
        game.players[&3].team,
        Some(Team::CounterTerrorist),
        "no move yet"
    );

    eng.alerts.clear();
    eng.key_sets.clear();
    let sent = restart_at(&mut game, &mut eng, 6.0);
    assert_eq!(game.players[&3].team, Some(Team::Terrorist));
    assert_eq!(game.players[&3].model, ModelName::Leet);
    for ent in [1, 5, 6] {
        assert_eq!(
            game.players[&ent].team,
            Some(Team::CounterTerrorist),
            "client {ent}"
        );
    }
    let count = |team| {
        game.players
            .values()
            .filter(|p| p.team == Some(team))
            .count()
    };
    assert_eq!(
        (count(Team::CounterTerrorist), count(Team::Terrorist)),
        (3, 2)
    );
    // SwitchTeam counts the players again, so the teams are no longer two apart.
    assert_eq!(game.rules.unbalanced_rounds, 0);
    assert!(eng
        .key_sets
        .contains(&(3, "model".to_string(), "leet".to_string())));
    assert!(of_kind(&game, &sent, Msg::TeamInfo).contains(&team_info_body(3, "TERRORIST")));
    let texts = of_kind(&game, &sent, Msg::TextMsg);
    let notice = text(HUD_PRINTNOTIFY, &["#Game_join_terrorist_auto", "bob"]);
    assert_eq!(
        texts.iter().filter(|b| **b == notice).count(),
        1,
        "{texts:?}"
    );
    assert!(
        !texts.contains(&warning),
        "the second unbalanced round does not warn"
    );
    assert!(eng.alerts.contains(&(
        AlertType::Logged,
        "\"bob<15><STEAM_ID_LAN><CT>\" joined team \"TERRORIST\" (auto)\n".to_string()
    )));
}

/// With mp_autoteambalance 0 neither restart moves anyone.
#[test]
fn balance_teams_moves_nobody_with_mp_autoteambalance_0() {
    let (mut game, mut eng) = four_against_one(&[("mp_autoteambalance", "0")]);
    frame(&mut game, &mut eng, 4.0);
    let sent = restart_at(&mut game, &mut eng, 6.0);
    for ent in [1, 3, 5, 6] {
        assert_eq!(
            game.players[&ent].team,
            Some(Team::CounterTerrorist),
            "client {ent}"
        );
    }
    let notice = text(HUD_PRINTNOTIFY, &["#Game_join_terrorist_auto", "bob"]);
    assert!(!of_kind(&game, &sent, Msg::TextMsg).contains(&notice));
}

/// The idle period the constructor sets: twice the round time (5 minutes), or
/// mp_autokick_timeout when it is above 0.
#[test]
fn the_idle_period_is_twice_the_round_time_or_the_autokick_timeout() {
    let (game, _) = server(&[], &[], 1.0);
    assert_eq!(game.rules.max_idle_period, 600.0);
    let (game, _) = server(&[], &[("mp_autokick_timeout", "20")], 1.0);
    assert_eq!(game.rules.max_idle_period, 20.0);
}

/// A CT (client 1, userid 7, "bob") that joined at 1.0, with a 20 s idle period.
fn idle_ct(autokick: &str) -> (Game, Double) {
    let (mut game, mut eng) = server(
        &["info_player_start"],
        &[("mp_autokick_timeout", "20"), ("mp_autokick", autokick)],
        1.0,
    );
    frame(&mut game, &mut eng, 1.0);
    eng.user_ids.insert(1, 7);
    game.client_user_info_changed(&mut eng, 1, "\\name\\bob\\");
    join(&mut game, &mut eng, 1, 2);
    eng.server_cmds.clear();
    eng.alerts.clear();
    (game, eng)
}

/// Runs a PreThink of client 1 at `t` and returns what it sent.
fn pre_think_at(game: &mut Game, eng: &mut Double, t: f32) -> Vec<(MsgDest, u8, Vec<u8>)> {
    eng.set_time(t);
    eng.sent.clear();
    game.player_pre_think(eng, 1);
    eng.sent.clone()
}

/// The idle kick with DropIdlePlayer: more than 20 s after the join (GetIntoGame) with no button
/// change, the 5 s check kicks by userid with the reason, prints
/// #Game_idle_kick to every console and logs it.
#[test]
fn an_idle_player_is_kicked_by_userid_after_the_idle_period() {
    let (mut game, mut eng) = idle_ct("1");
    pre_think_at(&mut game, &mut eng, 21.0);
    assert!(
        eng.server_cmds.is_empty(),
        "20 s idle is not more than the period"
    );
    // The check at 21.0 set the next one to 26.0.
    pre_think_at(&mut game, &mut eng, 22.0);
    assert!(eng.server_cmds.is_empty(), "no check before 26.0");
    let sent = pre_think_at(&mut game, &mut eng, 26.0);
    assert_eq!(
        eng.server_cmds,
        vec!["kick #7 \"Player idle\"\n".to_string()]
    );
    assert!(of_kind(&game, &sent, Msg::TextMsg)
        .contains(&text(HUD_PRINTCONSOLE, &["#Game_idle_kick", "bob"])));
    assert!(eng.alerts.contains(&(
        AlertType::Logged,
        "\"bob<7><STEAM_ID_LAN><CT>\" triggered \"Game_idle_kick\" (auto)\n".to_string()
    )));
}

/// pev->netname is the engine's cl->name, which takes the userinfo's name after each
/// ClientUserInfoChanged. A player that spawned unnamed and is named later is told and logged by
/// that name.
#[test]
fn an_idle_player_named_after_it_spawned_is_told_by_that_name() {
    let (mut game, mut eng) = server(
        &["info_player_start"],
        &[("mp_autokick_timeout", "20"), ("mp_autokick", "1")],
        1.0,
    );
    frame(&mut game, &mut eng, 1.0);
    eng.user_ids.insert(1, 7);
    join(&mut game, &mut eng, 1, 2);
    game.client_user_info_changed(&mut eng, 1, "\\name\\bob\\");
    eng.server_cmds.clear();
    eng.alerts.clear();
    pre_think_at(&mut game, &mut eng, 21.0);
    let sent = pre_think_at(&mut game, &mut eng, 26.0);
    assert_eq!(
        eng.server_cmds,
        vec!["kick #7 \"Player idle\"\n".to_string()]
    );
    assert!(of_kind(&game, &sent, Msg::TextMsg)
        .contains(&text(HUD_PRINTCONSOLE, &["#Game_idle_kick", "bob"])));
    assert!(eng.alerts.contains(&(
        AlertType::Logged,
        "\"bob<7><STEAM_ID_LAN><CT>\" triggered \"Game_idle_kick\" (auto)\n".to_string()
    )));
}

/// A button change restarts the idle time, so the player who pressed a button at 15.0 is not kicked
/// at 26.0 or 31.0.
#[test]
fn a_player_who_presses_a_button_is_not_kicked() {
    let (mut game, mut eng) = idle_ct("1");
    if let Some(v) = eng.ent_mut(1) {
        v.button = IN_ATTACK;
    }
    pre_think_at(&mut game, &mut eng, 15.0);
    if let Some(v) = eng.ent_mut(1) {
        v.button = 0;
    }
    pre_think_at(&mut game, &mut eng, 26.0);
    pre_think_at(&mut game, &mut eng, 31.0);
    assert!(eng.server_cmds.is_empty(), "{:?}", eng.server_cmds);
}

/// With mp_autokick 0 DropIdlePlayer returns first: no kick, no notice.
#[test]
fn mp_autokick_0_kicks_nobody() {
    let (mut game, mut eng) = idle_ct("0");
    let sent = pre_think_at(&mut game, &mut eng, 26.0);
    assert!(eng.server_cmds.is_empty());
    assert!(eng.alerts.is_empty());
    assert!(!of_kind(&game, &sent, Msg::TextMsg)
        .contains(&text(HUD_PRINTCONSOLE, &["#Game_idle_kick", "bob"])));
}

/// An assassination map: the first CT is the VIP. The freeze end radios "%!MRAD_VIP" to the CTs
/// and gives the VIP 227 speed. The VIP in the func_vip_safetyzone is logged and
/// disappears, whose win check ends the round as VIP_Escaped, with its director event, before the
/// VIP's own reward.
#[test]
fn the_vip_escapes_through_the_safety_zone() {
    let (mut game, mut eng) = started_match(&["func_vip_safetyzone", "info_vip_start"], &[]);
    assert!(game.players[&1].is_vip);

    let sent = frame(&mut game, &mut eng, 10.5);
    assert!(!game.rules.freeze_period);
    let radio = of_kind(&game, &sent, Msg::SendAudio);
    let has = |s: &[u8]| radio.iter().any(|b| b.windows(s.len()).any(|w| w == s));
    assert!(has(b"%!MRAD_VIP\0"), "the CTs hear the VIP sentence");
    assert_eq!(eng.ent(1).expect("client 1").maxspeed, 227.0);

    eng.set_time(20.0);
    eng.sent.clear();
    eng.alerts.clear();
    game.touch(&mut eng, 2, 1);
    let sent = eng.sent.clone();
    assert!(
        eng.alerts
            .iter()
            .any(|(_, line)| line.ends_with("<CT>\" triggered \"Escaped_As_VIP\"\n")),
        "{:?}",
        eng.alerts
    );
    let mut director = vec![9, super::death::DRC_CMD_EVENT];
    director.extend(1i16.to_le_bytes());
    director.extend(0i16.to_le_bytes());
    director.extend((15i32 | 1 << 9).to_le_bytes());
    assert!(sent.contains(&(MsgDest::Spec, super::death::SVC_DIRECTOR, director)));
    let audio = game.ids.get(Msg::SendAudio);
    let money = game.ids.get(Msg::Money);
    let won = sent.iter().position(|(_, k, _)| *k == audio);
    let paid = sent
        .iter()
        .rposition(|(d, k, _)| *d == MsgDest::One(1) && *k == money);
    assert!(won.is_some() && paid.is_some() && won < paid, "{sent:?}");
    assert_eq!(game.rules.win_status, WinStatus::Cts);
    assert!(game.players[&1].escaped);
    assert!(game.players[&1].death_think);
}

/// On an escape map a Terrorist entering func_escapezone is marked escaped, tells every Terrorist,
/// and immediately wins when the required half has escaped.
#[test]
fn a_terrorist_escaping_the_escape_zone_wins_the_round() {
    let (mut game, mut eng) = started_match(&["func_escapezone"], &[]);
    eng.set_time(20.0);
    eng.sent.clear();
    eng.alerts.clear();

    game.touch(&mut eng, 2, 4);

    assert!(game.players[&4].escaped);
    assert_eq!(game.rules.win_status, WinStatus::Terrorists);
    assert!(eng
        .alerts
        .iter()
        .any(|(_, line)| line.ends_with("<TERRORIST>\" triggered \"Terrorist_Escaped\"\n")));
    assert!(of_kind(&game, &eng.sent, Msg::TextMsg)
        .contains(&text(HUD_PRINTCENTER, &["#Terrorist_Escaped"])));
    assert!(of_kind(&game, &eng.sent, Msg::TextMsg)
        .contains(&text(HUD_PRINTCENTER, &["#Terrorists_Escaped"])));
}

/// With no escaper counted (a Terrorist who joined too late to spawn), the escape ratio is 0/0, a
/// NaN: a dead Terrorist ends the round as neutralized, and the float CT reward converts to
/// INT_MIN.
#[test]
fn a_nan_escape_ratio_neutralizes_with_an_int_min_ct_account() {
    let (mut game, mut eng) = started_match(&["func_escapezone"], &[]);
    game.rules.num_escapers = 0;
    kill(&mut eng, 4);

    let sent = check(&mut game, &mut eng, 20.0);

    assert_eq!(game.rules.win_status, WinStatus::Cts);
    assert_eq!(game.rules.account_ct, i32::MIN);
    assert!(of_kind(&game, &sent, Msg::TextMsg).contains(&text(
        HUD_PRINTCENTER,
        &["#Escaping_Terrorists_Neutralized"]
    )));
}

/// A lone Terrorist joins a bomb map: no round restart is pending, so GetIntoGame gives the C4 when
/// there is no bomber and no bomb. IsThereABomb counts any weapon_c4 entity, so a map that holds
/// one gives none.
#[test]
fn a_joining_terrorist_gets_the_c4_unless_a_weapon_c4_exists() {
    for (classnames, expected) in [
        (&["info_player_start", "func_bomb_target"][..], true),
        (
            &["info_player_start", "func_bomb_target", "weapon_c4"][..],
            false,
        ),
    ] {
        let (mut game, mut eng) = server(classnames, &[], 1.0);
        frame(&mut game, &mut eng, 1.0);
        join(&mut game, &mut eng, 1, 1);
        assert_eq!(game.rules.restart_round_time, 0.0);
        assert_eq!(game.players[&1].has_c4, expected, "{classnames:?}");
    }
}

/// GameDLLInit runs game_init.cfg at once and prints its version. hostage_debug and hostage_stop
/// exist only with hostage_ai_enable.
#[test]
fn the_hostage_cvars_need_hostage_ai_enable() {
    for (ai, expected) in [("0", false), ("1", true)] {
        let mut eng = Double::new(32);
        // A cvar that exists keeps its value, as one that game_init.cfg set.
        eng.cvar_register("hostage_ai_enable", ai, 0);
        Game::default().game_init(&mut eng);
        assert_eq!(eng.executed, ["exec game_init.cfg\n"]);
        assert!(eng.prints[0].starts_with("tinyhlds game version: "));
        for name in ["hostage_debug", "hostage_stop"] {
            let found = eng.registered.iter().any(|(n, _)| n == name);
            assert_eq!(found, expected, "{name} with hostage_ai_enable {ai}");
        }
    }
}

/// InstallGameRules runs game.cfg as the world spawns, before the other entities.
#[test]
fn the_world_runs_game_cfg() {
    let (_, eng) = server(&["worldspawn"], &[], 1.0);
    assert_eq!(eng.executed[0], "exec game.cfg\n");
}

/// `endround` ends the round for the side its one argument names, and as a draw without it. The
/// next round starts after mp_round_restart_delay.
#[test]
fn endround_ends_the_round_for_the_named_side() {
    for (line, status) in [
        (&["endround", "1"][..], WinStatus::Terrorists),
        (&["endround", "t"], WinStatus::Terrorists),
        (&["EndRound", "2"], WinStatus::Cts),
        (&["endround", "CT"], WinStatus::Cts),
        (&["endround", "3"], WinStatus::Draw),
        (&["endround"], WinStatus::Draw),
        (&["endround", "1", "2"], WinStatus::Draw),
    ] {
        let (mut game, mut eng) = started_match(&[], &[("mp_round_restart_delay", "2")]);
        eng.set_time(20.0);
        assert!(game.console_command(&mut eng, line));
        assert_eq!(game.rules.win_status, status, "{line:?}");
        assert_eq!(game.rules.restart_round_time, 22.0);
    }
}

/// `swapteams` moves every player to the other team, swaps the wins and restarts the round after
/// its argument in seconds, 1 when it is not given. 0 does not restart.
#[test]
fn swapteams_swaps_the_players_and_the_wins() {
    for (line, restart) in [
        (&["swapteams"][..], 1.0),
        (&["swapteams", "3"], 3.0),
        (&["swapteams", "0"], 0.0),
    ] {
        let (mut game, mut eng) = started_match(&[], &[]);
        game.rules.ct_wins = 5;
        game.rules.t_wins = 2;
        assert!(game.console_command(&mut eng, line));
        assert_eq!(game.players[&1].team, Some(Team::Terrorist));
        assert_eq!(game.players[&4].team, Some(Team::CounterTerrorist));
        assert_eq!((game.rules.ct_wins, game.rules.t_wins), (2, 5));
        let delay = eng.cvar_get_float(CvarRef::Name("sv_restartround"));
        assert_eq!(delay, restart, "{line:?}");
    }
}

/// A CT with a defuser keeps its weapon in hand when it changes sides, and each change counts the
/// players again.
#[test]
fn swapteams_takes_the_defuser_and_counts_the_players_again() {
    let (mut game, mut eng) = started_match(&[], &[]);
    let player = game.players.get_mut(&1).expect("a CT");
    player.has_defuser = true;
    let active = player.active;
    assert!(active.is_some());
    (game.rules.num_ct, game.rules.num_t) = (5, 5);
    game.console_command(&mut eng, &["swapteams"]);
    let player = &game.players[&1];
    assert_eq!((player.has_defuser, player.active), (false, active));
    assert_eq!((game.rules.num_ct, game.rules.num_t), (1, 1));
}

/// An HLTV proxy stays out of the swap.
#[test]
fn swapteams_leaves_an_hltv_proxy_alone() {
    let (mut game, mut eng) = started_match(&[], &[]);
    eng.ent_mut(1).expect("player 1").flags |= FL_PROXY;
    game.console_command(&mut eng, &["swapteams"]);
    assert_eq!(game.players[&1].team, Some(Team::CounterTerrorist));
}

/// `game version` prints the version, the date and the source. `game` with another word prints
/// nothing, and other commands are not the game's.
#[test]
fn game_version_prints_three_lines() {
    let (mut game, mut eng) = server(&[], &[], 1.0);
    eng.prints.clear();
    assert!(game.console_command(&mut eng, &["game", "Version"]));
    assert_eq!(eng.prints.len(), 3, "{:?}", eng.prints);
    assert!(game.console_command(&mut eng, &["game"]));
    assert_eq!(eng.prints.len(), 3);
    assert!(!game.console_command(&mut eng, &["status"]));
}

/// Reset strips each player before the new round begins, and the bomb goes to the next Terrorist:
/// no restart sets m_iC4Guy back.
#[test]
fn an_sv_restart_strips_the_players_first_and_gives_the_bomb_to_the_next_terrorist() {
    let (mut game, mut eng) = server(&["info_bomb_target"], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    for ent in [1, 3, 4] {
        join(&mut game, &mut eng, ent, 1);
    }
    let carriers = |game: &Game| [1, 3, 4].map(|ent| game.players[&ent].has_c4);
    assert_eq!(carriers(&game), [true, false, false]);
    eng.cvar_set_float(CvarRef::Name("sv_restart"), 1.0);
    frame(&mut game, &mut eng, 6.0);
    let sent = frame(&mut game, &mut eng, 8.0);
    assert_eq!(carriers(&game), [false, true, false]);
    let score = first_to(&game, &sent, Msg::ScoreInfo, MsgDest::All);
    let dest = MsgDest::One(1);
    let strip = first_to(&game, &sent, Msg::CurWeapon, dest).expect("no weapon any more");
    assert!(Some(strip) < score, "{sent:?}");
}

mod kill_notice;

/// Pins SV_PrintEntities_f with CaseInsensitiveHash: one log line for each entity but the world,
/// the classes by their hash of 2048 ("ba" is 291, "a" is 97), and the entities of one class by
/// their number.
#[test]
fn print_ent_logs_the_entities_by_the_hash_of_their_class() {
    let (mut game, mut eng) = (Game::default(), Double::new(16));
    for (ent, class) in [(0, "worldspawn"), (3, "ba"), (4, "a"), (5, "ba")] {
        eng.ent_mut(ent).expect("an edict").classname = class.to_string();
        game.state.set_kind(ent, Kind::InfoTarget);
    }
    assert!(game.console_command(&mut eng, &["print_ent"]));
    let lines: Vec<_> = (eng.alerts.iter())
        .map(|(kind, text)| {
            assert_eq!(*kind, AlertType::Logged);
            let (line, address) = text.rsplit_once(' ').expect("an address");
            assert!(address.starts_with("0x") && address.ends_with('\n'));
            line
        })
        .collect();
    assert_eq!(lines, ["Print: a 4", "Print: ba 3", "Print: ba 5"]);
}

/// Pins SV_LoopPerformance_f: two lines with a time of four decimals.
#[test]
fn perf_test_tells_two_times() {
    let (mut game, mut eng) = (Game::default(), Double::new(16));
    assert!(game.console_command(&mut eng, &["perf_test"]));
    let [old, new] = &eng.prints[..] else {
        panic!("{:?}", eng.prints);
    };
    for (line, head) in [(old, "old"), (new, "new")] {
        let time = line.strip_prefix(&format!(" Time in {head} search loop "));
        let time = time.and_then(|t| t.strip_suffix('\n')).expect(line);
        assert!(
            time.parse::<f64>().is_ok() && time.split_once('.').is_some_and(|t| t.1.len() == 4)
        );
    }
}

/// What the handlers on the server's own chains saw.
type Seen = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

fn seen(log: &Seen) -> Vec<String> {
    std::mem::take(&mut *log.lock().expect("the log"))
}

#[test]
fn a_clients_join_commands_run_the_join_hooks() {
    let (mut game, mut eng) = server(&[], &[], 1.0);
    let log = Seen::default();
    let l = log.clone();
    game.combat_hooks_mut()
        .choose_team
        .on_pre(gs_hooks::PRIORITY_DEFAULT, move |_, _, a| {
            let line = format!("team {} {}", a.player, a.slot);
            l.lock().expect("the log").push(line);
            gs_hooks::Status::Ignored
        });
    let l = log.clone();
    game.combat_hooks_mut()
        .choose_appearance
        .on_pre(gs_hooks::PRIORITY_DEFAULT, move |_, _, a| {
            let line = format!("class {} {}", a.player, a.slot);
            l.lock().expect("the log").push(line);
            gs_hooks::Status::Ignored
        });
    join(&mut game, &mut eng, 1, 2);
    assert_eq!(seen(&log), ["team 1 2", "class 1 1"]);
}

#[test]
fn a_blocked_choose_team_keeps_the_player_where_they_were() {
    let (mut game, mut eng) = server(&[], &[], 1.0);
    game.combat_hooks_mut()
        .choose_team
        .on_pre(gs_hooks::PRIORITY_DEFAULT, |_, _, _| {
            gs_hooks::Status::Supercede(false)
        });
    game.client_put_in_server(&mut eng, 1);
    game.player_pre_think(&mut eng, 1);
    game.player_pre_think(&mut eng, 1);
    let before = game.players.get(&1).map(|p| (p.team, p.joining, p.menu));
    assert!(game.client_command(&mut eng, 1, "jointeam 2"));
    let after = game.players.get(&1).map(|p| (p.team, p.joining, p.menu));
    assert_eq!(after, before);
    assert_eq!(after.and_then(|a| a.0), None);
}

#[test]
fn a_name_change_runs_set_user_info_name() {
    let (mut game, mut eng) = server(&[], &[], 1.0);
    let log = Seen::default();
    let l = log.clone();
    game.combat_hooks_mut().set_user_info_name.on_pre(
        gs_hooks::PRIORITY_DEFAULT,
        move |_, _, a| {
            let line = format!("{} {}", a.player, a.name);
            l.lock().expect("the log").push(line);
            gs_hooks::Status::Ignored
        },
    );
    join(&mut game, &mut eng, 1, 2);
    game.client_user_info_changed(&mut eng, 1, "\\name\\Old");
    seen(&log);
    game.client_user_info_changed(&mut eng, 1, "\\name\\New");
    assert_eq!(seen(&log), ["1 New"]);
}

#[test]
fn a_round_restart_runs_add_account_for_the_round_bonus() {
    let (mut game, mut eng) = server(&[], &[], 1.0);
    frame(&mut game, &mut eng, 1.0);
    join(&mut game, &mut eng, 1, 2);
    join(&mut game, &mut eng, 4, 1);
    let log = Seen::default();
    let l = log.clone();
    game.combat_hooks_mut()
        .add_account
        .on_pre(gs_hooks::PRIORITY_DEFAULT, move |_, _, a| {
            if a.reward == crate::player::money::RewardType::RoundBonus as i32 {
                l.lock().expect("the log").push(a.player.to_string());
            }
            gs_hooks::Status::Ignored
        });
    frame(&mut game, &mut eng, 4.0);
    assert_eq!(seen(&log), ["1", "4"]);
}

/// Logs the observer, speed and impulse hooks of the server's own chains.
fn watch_client_hooks(game: &mut Game) -> Seen {
    let log = Seen::default();
    macro_rules! watch {
        ($hook:ident) => {
            let l = log.clone();
            game.combat_hooks_mut()
                .$hook
                .on_pre(gs_hooks::PRIORITY_DEFAULT, move |_, _, a| {
                    let line = format!("{} {}", stringify!($hook), a.player);
                    l.lock().expect("the log").push(line);
                    gs_hooks::Status::Ignored
                });
        };
    }
    watch!(start_death_cam);
    watch!(start_observer);
    watch!(observer_set_mode);
    watch!(impulse_commands);
    watch!(reset_max_speed);
    log
}

#[test]
fn a_dead_players_death_camera_and_specmode_run_the_observer_hooks() {
    let (mut game, mut eng) = started_match(&[], &[]);
    let log = watch_client_hooks(&mut game);
    game.client_kill(&mut eng, 1);
    for t in 1..40 {
        eng.set_time(20.0 + t as f32 * 0.5);
        game.player_pre_think(&mut eng, 1);
    }
    let lines = seen(&log);
    let death: Vec<&str> = lines
        .iter()
        .map(String::as_str)
        .filter(|l| l.starts_with("start_") || l.starts_with("observer_"))
        .collect();
    assert_eq!(
        death,
        [
            "start_death_cam 1",
            "start_observer 1",
            "observer_set_mode 1"
        ]
    );
    assert!(game.client_command(&mut eng, 1, "specmode 3"));
    assert_eq!(seen(&log), ["observer_set_mode 1"]);
}

#[test]
fn an_impulse_and_a_weapon_change_run_their_hooks() {
    let (mut game, mut eng) = started_match(&[], &[]);
    let log = watch_client_hooks(&mut game);
    eng.set_time(20.0);
    eng.ent_mut(1).expect("an edict").impulse = 99;
    game.players.get_mut(&1).expect("a player").next_attack = 0.0;
    game.player_post_think(&mut eng, 1);
    assert_eq!(seen(&log), ["impulse_commands 1"]);
    assert!(game.client_command(&mut eng, 1, "weapon_knife"));
    assert_eq!(seen(&log), ["reset_max_speed 1"]);
}
