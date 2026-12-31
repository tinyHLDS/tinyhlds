//! The hooks of the round and of the rules of players. For each: a handler sees the calls with
//! the arguments below, Supercede leaves what the original changes as it was, and Override
//! replaces a result. The last tests go in through the server frame and what a client does.

use std::sync::{Arc, Mutex};

use gs_hooks::surface::{CvarRef, EngineApi, GameDll};
use gs_hooks::{CombatHooks, Status, PRIORITY_DEFAULT};

use super::{event, WinStatus};
use crate::buy::tests::map_with;
use crate::double::Double;
use crate::player::Msg;
use crate::player::Team;
use crate::Game;

/// The CT and the T of every world.
const CT: u16 = 1;
const T: u16 = 2;

struct World {
    game: Game,
    eng: Double,
}

fn connect(w: &mut World, ent: u16) {
    w.game.client_put_in_server(&mut w.eng, ent);
    w.game.player_pre_think(&mut w.eng, ent);
    w.game.player_pre_think(&mut w.eng, ent);
}

fn join(w: &mut World, ent: u16, team: &str) {
    connect(w, ent);
    for cmd in [format!("jointeam {team}"), "joinclass 1".to_string()] {
        assert!(w.game.client_command(&mut w.eng, ent, &cmd), "{cmd}");
    }
    w.game.player_pre_think(&mut w.eng, ent);
}

/// A map with no player.
fn empty() -> World {
    let mut w = World {
        game: Game::default(),
        eng: Double::new(64),
    };
    // Without it worldspawn picks the training rules.
    w.eng.cvar_register("deathmatch", "1", 0);
    map_with(&mut w.game, &mut w.eng, "2", false);
    // The message ids are linked here.
    w.game.server_activate(&mut w.eng, 32);
    w
}

/// A CT and a T, with the restart of "Game Commencing" still to come.
fn world() -> World {
    let mut w = empty();
    join(&mut w, CT, "2");
    join(&mut w, T, "1");
    w
}

/// The same past that restart and the freeze time.
fn live() -> World {
    let mut w = world();
    frame(&mut w, 10.0);
    frame(&mut w, 30.0);
    w
}

fn frame(w: &mut World, now: f32) {
    w.eng.set_time(now);
    w.game.start_frame(&mut w.eng);
}

fn count(w: &World, msg: Msg) -> usize {
    let kind = w.game.ids.get(msg);
    w.eng.sent.iter().filter(|(_, k, _)| *k == kind).count()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Watch,
    Block,
    Replace,
}

type Log = Arc<Mutex<Vec<String>>>;

fn status<R>(mode: Mode, block: R, replace: R) -> Status<R> {
    match mode {
        Mode::Watch => Status::Ignored,
        Mode::Block => Status::Supercede(block),
        Mode::Replace => Status::Override(replace),
    }
}

/// Registers a handler on `$hook` that logs `$args` and answers by `$mode`.
macro_rules! probe {
    ($hook:ident, $block:expr, $replace:expr, |$a:ident| $args:expr) => {
        |hooks: &mut CombatHooks, mode: Mode, log: Log| {
            hooks.$hook.on_pre(PRIORITY_DEFAULT, move |_, _, $a| {
                log.lock().expect("the log").push(format!("{:?}", $args));
                status(mode, $block, $replace)
            });
        }
    };
}

struct Case<R> {
    setup: fn() -> World,
    register: fn(&mut CombatHooks, Mode, Log),
    run: fn(&mut World) -> R,
    /// The arguments of each call, as the probe formats them.
    calls: &'static [&'static str],
}

/// Runs a case under `mode` and checks the calls.
fn play<R>(case: &Case<R>, mode: Mode) -> R {
    let mut w = (case.setup)();
    w.eng.sent.clear();
    w.eng.sounds.clear();
    let log = Log::default();
    (case.register)(w.game.combat_hooks_mut(), mode, log.clone());
    let result = (case.run)(&mut w);
    assert_eq!(*log.lock().expect("the log"), case.calls, "{mode:?}");
    result
}

/// A hook with no result: `run` gives what the original changes, which a block stops.
fn check_void<R: PartialEq + std::fmt::Debug>(case: Case<R>) {
    assert_ne!(
        play(&case, Mode::Watch),
        play(&case, Mode::Block),
        "is not blocked"
    );
}

/// A hook with a result: `run` gives the result.
fn check_result<R: PartialEq + std::fmt::Debug>(
    case: Case<R>,
    natural: R,
    blocked: R,
    replaced: R,
) {
    assert_eq!(play(&case, Mode::Watch), natural);
    assert_eq!(play(&case, Mode::Block), blocked);
    assert_eq!(play(&case, Mode::Replace), replaced);
}

/// The T is dead, so the round is the CTs'.
fn terrorists_dead() -> World {
    let mut w = live();
    w.eng.ent_mut(T).expect("the edict").deadflag = 2;
    w
}

#[test]
fn round_end_and_the_win_check() {
    let round_end = probe!(round_end, false, false, |a| (a.win_status, a.event));
    fn run(w: &mut World) -> (bool, usize) {
        let game = &mut w.game;
        let hooks = game.combat_hooks.get_mut().expect("the hooks");
        let ended = game.rules.round_end(
            &mut w.eng,
            &game.ids,
            &mut game.players,
            hooks,
            WinStatus::Cts,
            event::CTS_WIN,
        );
        (ended, w.eng.sent.len().min(1))
    }
    check_result(
        Case {
            setup: live,
            register: round_end,
            run,
            calls: &["(1, 8)"],
        },
        (true, 1),
        (false, 0),
        // Override runs the original and gives its own result.
        (false, 1),
    );
    check_void(Case {
        setup: terrorists_dead,
        register: probe!(check_win_conditions, (), (), |_a| ()),
        run: |w| {
            let game = &mut w.game;
            let hooks = game.combat_hooks.get_mut().expect("the hooks");
            game.rules
                .check_win_conditions(&mut w.eng, &game.ids, &mut game.players, hooks);
            w.eng.sent.len()
        },
        calls: &["()"],
    });
}

/// The frame of the restart that sv_restart asked for, one frame after it was read.
fn restart_due() -> World {
    let mut w = live();
    w.eng.cvar_set_string(CvarRef::Name("sv_restart"), "1");
    frame(&mut w, 32.0);
    w.eng.set_time(34.0);
    w
}

#[test]
fn restart_round_clean_up_and_freeze_end() {
    fn restart(w: &mut World) -> usize {
        w.game.start_frame(&mut w.eng);
        count(w, Msg::ResetHUD)
    }
    check_void(Case {
        setup: restart_due,
        register: probe!(restart_round, (), (), |_a| ()),
        run: restart,
        calls: &["()"],
    });
    check_void(Case {
        setup: restart_due,
        register: probe!(clean_up_map, (), (), |_a| ()),
        // The decal reset event ends the clean up.
        run: |w| {
            w.game.start_frame(&mut w.eng);
            w.eng.events.len()
        },
        calls: &["()"],
    });
    check_void(Case {
        setup: || {
            let mut w = restart_due();
            w.game.start_frame(&mut w.eng);
            w.eng.set_time(60.0);
            w
        },
        register: probe!(on_round_freeze_end, (), (), |_a| ()),
        run: |w| {
            w.game.start_frame(&mut w.eng);
            w.eng.sent.len()
        },
        calls: &["()"],
    });
}

#[test]
fn think() {
    check_void(Case {
        setup: || {
            let mut w = live();
            w.eng.cvar_set_string(CvarRef::Name("sv_restart"), "1");
            w.eng.set_time(32.0);
            w
        },
        register: probe!(rules_think, (), (), |_a| ()),
        run: |w| {
            w.game.start_frame(&mut w.eng);
            w.eng.sent.len()
        },
        calls: &["()"],
    });
}

#[test]
fn balance_teams() {
    check_void(Case {
        setup: || {
            let mut w = live();
            join(&mut w, 3, "2");
            for p in w.game.players.values_mut() {
                p.team = Some(Team::Terrorist);
            }
            (w.game.rules.num_ct, w.game.rules.num_t) = (0, 3);
            for ent in 1..=3 {
                w.eng.user_ids.insert(ent, i32::from(ent));
            }
            w
        },
        register: probe!(balance_teams, (), (), |_a| ()),
        run: |w| {
            let game = &mut w.game;
            let hooks = game.combat_hooks.get_mut().expect("the hooks");
            game.rules.balance_teams(
                &mut w.eng,
                &game.ids,
                &mut game.state.bots,
                &mut game.players,
                hooks,
            );
            game.players
                .values()
                .filter(|p| p.team == Some(Team::CounterTerrorist))
                .count()
        },
        calls: &["()"],
    });
}

#[test]
fn intermission_and_the_level_change() {
    fn intermission(w: &mut World) {
        let game = &mut w.game;
        let hooks = game.combat_hooks.get_mut().expect("the hooks");
        game.rules.go_to_intermission(&mut w.eng, hooks, 40.0);
    }
    check_void(Case {
        setup: live,
        register: probe!(go_to_intermission, (), (), |_a| ()),
        run: |w| {
            intermission(w);
            w.game.rules.is_game_over()
        },
        calls: &["()"],
    });
    check_void(Case {
        setup: || {
            let mut w = live();
            intermission(&mut w);
            w.eng.set_time(500.0);
            w
        },
        register: probe!(change_level, (), (), |_a| ()),
        run: |w| {
            w.game.start_frame(&mut w.eng);
            w.eng.level_changes.len()
        },
        calls: &["()"],
    });
}

#[test]
fn map_conditions_deactivate_and_the_rules() {
    check_void(Case {
        setup: || {
            let mut w = empty();
            w.eng.ent_mut(30).expect("the edict").classname = "info_bomb_target".to_string();
            w
        },
        register: probe!(check_map_conditions, (), (), |_a| ()),
        run: |w| {
            let game = &mut w.game;
            let hooks = game.combat_hooks.get_mut().expect("the hooks");
            game.rules.check_map_conditions(&mut w.eng, hooks);
            game.rules.map_has_bomb_target()
        },
        calls: &["()"],
    });
    // The original is empty here, as it is outside a career game.
    let case = Case {
        setup: live,
        register: probe!(rules_server_deactivate, (), (), |_a| ()),
        run: |w| w.game.server_deactivate(&mut w.eng),
        calls: &["()"],
    };
    play(&case, Mode::Watch);
    check_void(Case {
        setup: || World {
            game: Game::default(),
            eng: Double::new(64),
        },
        register: probe!(install_game_rules, (), (), |_a| ()),
        run: |w| {
            w.game.game_init(&mut w.eng);
            w.eng.ent_mut(0).expect("the world").classname = "worldspawn".to_string();
            w.game.key_value(&mut w.eng, 0, "classname", "worldspawn");
            w.game.spawn(&mut w.eng, 0);
            w.game.state.new_rules.is_some()
        },
        calls: &["()"],
    });
}

#[test]
fn fall_damage_take_damage_and_respawn() {
    check_result(
        Case {
            setup: live,
            register: probe!(fplayer_fall_damage, 3.0, 4.0, |a| a.player),
            run: |w| {
                let game = &mut w.game;
                let hooks = game.combat_hooks.get_mut().expect("the hooks");
                crate::combat::damage::player_fall_damage(&mut w.eng, hooks, CT, 580.0)
            },
            calls: &["1"],
        },
        16.666668,
        3.0,
        4.0,
    );
    check_result(
        Case {
            setup: live,
            register: probe!(fplayer_can_take_damage, false, false, |a| (
                a.player, a.attacker
            )),
            run: |w| {
                let (_, actors) = w.game.split();
                crate::combat::damage::can_take_damage(&actors, &mut w.eng, T, CT)
            },
            calls: &["(2, 1)"],
        },
        true,
        false,
        false,
    );
    check_result(
        Case {
            setup: live,
            register: probe!(fplayer_can_respawn, true, true, |a| a.player),
            run: |w| {
                let game = &mut w.game;
                let hooks = game.combat_hooks.get_mut().expect("the hooks");
                game.rules
                    .fplayer_can_respawn(&mut w.eng, &game.ids, &game.players, CT, hooks)
            },
            calls: &["1"],
        },
        false,
        true,
        true,
    );
}

#[test]
fn player_spawn_and_its_spot() {
    fn restart(w: &mut World) -> usize {
        w.game.start_frame(&mut w.eng);
        count(w, Msg::ResetHUD)
    }
    check_void(Case {
        setup: restart_due,
        register: probe!(rules_player_spawn, (), (), |a| a.player),
        run: restart,
        calls: &["1", "2"],
    });
    fn spot(w: &mut World) -> Option<u16> {
        let (state, mut actors) = w.game.split();
        let team = Some(Team::CounterTerrorist);
        crate::player::join::spawn_spot(
            state,
            &mut actors,
            &mut w.eng,
            CT,
            team,
            false,
            |_, _, _, _| {},
        )
        .0
        .ent
    }
    let case = Case {
        setup: live,
        register: probe!(get_player_spawn_spot, None, Some(30), |a| a.player),
        run: spot,
        calls: &["1"],
    };
    assert!(play(&case, Mode::Watch).is_some());
    assert_eq!(play(&case, Mode::Block), None);
    assert_eq!(play(&case, Mode::Replace), Some(30));
}

#[test]
fn user_info() {
    check_void(Case {
        setup: live,
        register: probe!(rules_client_user_info_changed, (), (), |a| (
            a.player, &a.info
        )),
        run: |w| {
            let info = "\\name\\al\\_vgui_menus\\0\\_ah\\0\\";
            assert!(w
                .game
                .client_user_info_changed(&mut w.eng, CT, info)
                .is_none());
            format!("{:?}", w.game.players.get(&CT))
        },
        calls: &[r#"(1, "\\name\\al\\_vgui_menus\\0\\_ah\\0\\")"#],
    });
}

#[test]
fn a_kill_and_its_death_notice() {
    fn kill(w: &mut World) -> usize {
        w.game.client_kill(&mut w.eng, CT);
        count(w, Msg::DeathMsg)
    }
    check_void(Case {
        setup: live,
        register: probe!(player_killed, (), (), |a| (a.victim, a.killer)),
        run: kill,
        calls: &["(1, 1)"],
    });
    check_void(Case {
        setup: live,
        register: probe!(death_notice, (), (), |a| (a.victim, a.killer)),
        run: kill,
        calls: &["(1, 1)"],
    });
    check_void(Case {
        setup: live,
        register: probe!(send_death_message, (), (), |a| (
            a.killer, a.victim, &a.weapon
        )),
        run: kill,
        calls: &[r#"(Some(1), 1, "world")"#],
    });
}

/// A third client who has connected and picks the Terrorists.
fn third() -> World {
    let mut w = live();
    connect(&mut w, 3);
    w
}

fn pick_terrorists(w: &mut World) -> bool {
    w.game.client_command(&mut w.eng, 3, "jointeam 1");
    w.game.players.get(&3).and_then(|p| p.team) == Some(Team::Terrorist)
}

#[test]
fn team_full_and_stacked() {
    check_result(
        Case {
            setup: third,
            register: probe!(team_full, true, true, |a| a.team),
            run: pick_terrorists,
            calls: &["1"],
        },
        true,
        false,
        false,
    );
    check_result(
        Case {
            setup: third,
            register: probe!(team_stacked, true, true, |a| (a.new_team, a.cur_team)),
            run: pick_terrorists,
            calls: &["(1, 0)"],
        },
        true,
        false,
        false,
    );
}

/// The CT's client has a voice module, and the T is on the other team.
fn listening() -> World {
    let mut w = live();
    assert!(w.game.client_command(&mut w.eng, CT, "VModEnable 1"));
    w.eng.frametime = 1.0;
    w
}

/// The bodies of the VoiceMask messages of a frame.
fn masks(w: &mut World) -> Vec<Vec<u8>> {
    w.eng.sent.clear();
    w.game.start_frame(&mut w.eng);
    let kind = w.game.ids.get(Msg::VoiceMask);
    let sent = w.eng.sent.iter().filter(|(_, k, _)| *k == kind);
    let out: Vec<_> = sent.map(|(_, _, body)| body.clone()).collect();
    out
}

#[test]
fn voice_between_teams() {
    let case = Case {
        setup: listening,
        register: probe!(can_player_hear_player, false, true, |a| (
            a.listener, a.sender
        )),
        run: masks,
        calls: &["(1, 1)", "(1, 2)"],
    };
    // The first long of the body is who is heard: by the rules the CT hears only himself.
    let heard = |mode| play(&case, mode).first().map(|body| body[0]);
    assert_eq!(heard(Mode::Watch), Some(0b01));
    // Nobody heard is the mask the client has already.
    assert_eq!(heard(Mode::Block), None);
    assert_eq!(heard(Mode::Replace), Some(0b11));
}

#[test]
fn internal_command() {
    check_void(Case {
        setup: live,
        register: probe!(internal_command, (), (), |a| (a.player, &a.command, &a.arg)),
        run: |w| {
            assert!(w.game.client_command(&mut w.eng, CT, "drop"));
            w.game.state.weaponboxes.len()
        },
        calls: &[r#"(1, "drop", "")"#],
    });
}

#[test]
fn an_edited_command_is_the_one_that_runs() {
    let mut w = third();
    w.game
        .combat_hooks_mut()
        .internal_command
        .on_pre(PRIORITY_DEFAULT, |_, _, a| {
            if a.command == "jointeam" {
                a.arg = "2";
            }
            Status::Ignored
        });
    w.game.client_command(&mut w.eng, 3, "jointeam 1");
    assert_eq!(
        w.game.players.get(&3).and_then(|p| p.team),
        Some(Team::CounterTerrorist)
    );
}

#[test]
fn a_blocked_round_end_leaves_the_round_running() {
    let mut w = live();
    w.game
        .combat_hooks_mut()
        .round_end
        .on_pre(PRIORITY_DEFAULT, |_, _, _| Status::Supercede(false));
    w.eng.sent.clear();
    w.game.client_kill(&mut w.eng, T);
    assert!(!w.game.rules.round_restart_pending());
}

/// The result, event and delay of every RoundEnd.
fn round_ends(w: &mut World) -> Arc<Mutex<Vec<(i32, i32, f32)>>> {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let log = calls.clone();
    w.game
        .combat_hooks_mut()
        .round_end
        .on_pre(PRIORITY_DEFAULT, move |_, _, a| {
            let call = (a.win_status, a.event, a.delay);
            log.lock().expect("the log").push(call);
            Status::Ignored
        });
    calls
}

#[test]
fn an_elimination_and_sv_restart_end_the_round_through_round_end() {
    let mut w = live();
    let calls = round_ends(&mut w);
    w.game.client_kill(&mut w.eng, T);
    assert_eq!(*calls.lock().expect("the log"), [(1, event::CTS_WIN, 5.0)]);
    assert!(w.game.rules.round_restart_pending());

    let mut w = live();
    let calls = round_ends(&mut w);
    w.eng.cvar_set_string(CvarRef::Name("sv_restart"), "1");
    frame(&mut w, 32.0);
    assert_eq!(
        *calls.lock().expect("the log"),
        [(0, event::GAME_RESTART, 1.0)]
    );
}
