//! The player hooks, one table per group. For each hook: a handler sees one call with the
//! arguments below, Supercede leaves the world as it was, and Override replaces a result.

use std::sync::{Arc, Mutex};

use gs_hooks::surface::{EngineApi, TraceResult};
use gs_hooks::{CombatHooks, Status, PRIORITY_DEFAULT};

use crate::actors::{living, Tables};
use crate::bots::BotManager;
use crate::double::Double;
use crate::entity::GameState;
use crate::player::anim::{Hit, PlayerAnim};
use crate::player::money::RewardType;
use crate::player::{self, ArmorType, Joining, Team};
use crate::{combat, maprules, weapons};

const P: u16 = 1;
const OTHER: u16 = 7;

struct World {
    game: GameState,
    eng: Double,
    t: Tables,
    bots: BotManager,
}

impl World {
    fn new() -> Self {
        let mut eng = Double::new(16);
        eng.set_time(100.0);
        living(&mut eng, P);
        living(&mut eng, OTHER);
        let mut t = Tables::with_players(&[P, OTHER]);
        for (ent, team) in [(P, Team::CounterTerrorist), (OTHER, Team::Terrorist)] {
            let player = t.players.get_mut(&ent).expect("a player");
            player.team = Some(team);
            player.joining = Joining::Joined;
            eng.ent_mut(ent).expect("an edict").max_health = 100.0;
        }
        Self {
            game: GameState::default(),
            eng,
            t,
            bots: BotManager::default(),
        }
    }

    fn player(&mut self) -> &mut player::Player {
        self.t.players.get_mut(&P).expect("the player")
    }

    /// A spawn spot at `x` in edict `e`.
    fn spot(&mut self, e: u16, x: f32) {
        let v = self.eng.ent_mut(e).expect("an edict");
        v.classname = "info_vip_start".to_string();
        v.origin = [x, 0.0, 0.0];
    }

    /// What a port can change and a test can see.
    fn snapshot(&self) -> String {
        let edicts: Vec<_> = (0..16).map(|e| self.eng.ent(e)).collect();
        format!(
            "{:?}{edicts:?}{:?}{:?}{:?}{:?}{:?}{:?}",
            self.game.last_ct_spawn,
            self.t.players,
            self.eng.sent,
            self.eng.sounds,
            self.eng.key_sets,
            self.eng.removed,
            self.eng.commands,
        ) + &format!("{:?}{:?}", self.eng.server_cmds, self.eng.alerts)
    }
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
    name: &'static str,
    setup: fn(&mut World),
    register: fn(&mut CombatHooks, Mode, Log),
    run: fn(&mut World) -> R,
    /// The arguments, as the probe formats them.
    args: &'static str,
}

/// Runs a case under `mode`: the result, and whether the world changed.
fn play<R>(case: &Case<R>, mode: Mode) -> (R, bool) {
    let mut w = World::new();
    (case.setup)(&mut w);
    let log = Log::default();
    (case.register)(&mut w.t.hooks, mode, log.clone());
    let before = w.snapshot();
    let result = (case.run)(&mut w);
    let calls = log.lock().expect("the log").clone();
    assert_eq!(calls, [case.args], "{} {mode:?}", case.name);
    (result, before != w.snapshot())
}

fn check_void(cases: &[Case<()>]) {
    for case in cases {
        assert!(play(case, Mode::Watch).1, "{} does nothing", case.name);
        assert!(!play(case, Mode::Block).1, "{} is not blocked", case.name);
    }
}

/// As [`check_void`], for a hook with a result: `replaced` is what the override gives.
fn check_result<R: PartialEq + std::fmt::Debug>(case: Case<R>, blocked: R, replaced: R) {
    assert!(play(&case, Mode::Watch).1, "{} does nothing", case.name);
    let (result, changed) = play(&case, Mode::Block);
    assert!(!changed, "{} is not blocked", case.name);
    assert_eq!(result, blocked, "{}", case.name);
    let (result, changed) = play(&case, Mode::Replace);
    assert!(changed, "{} skips the original on override", case.name);
    assert_eq!(result, replaced, "{}", case.name);
}

#[test]
fn health_score_and_money_hooks() {
    check_result(
        Case {
            name: "take_health",
            setup: |w| w.eng.ent_mut(P).expect("an edict").health = 50.0,
            register: probe!(take_health, false, false, |a| (a.player, a.health, a.bits)),
            run: |w| {
                let player = w.t.players.get_mut(&P).expect("the player");
                player::time_damage::take_health(&mut w.eng, player, P, 10.0, 0, &w.t.hooks)
            },
            args: "(1, 10.0, 0)",
        },
        false,
        false,
    );
    check_void(&[
        Case {
            name: "add_points",
            setup: |_| {},
            register: probe!(add_points, (), (), |a| (
                a.player,
                a.score,
                a.allow_negative
            )),
            run: |w| {
                maprules::add_points(&mut w.eng, &w.t.ids, &w.t.players, P, 3, true, &w.t.hooks)
            },
            args: "(1, 3, true)",
        },
        Case {
            name: "add_points_to_team",
            setup: |w| {
                w.t.players.get_mut(&OTHER).expect("a player").team = Some(Team::CounterTerrorist)
            },
            register: probe!(add_points_to_team, (), (), |a| (
                a.player,
                a.score,
                a.allow_negative
            )),
            run: |w| {
                maprules::add_points_to_team(
                    &mut w.eng,
                    &w.t.ids,
                    &w.t.players,
                    P,
                    2,
                    false,
                    &w.t.hooks,
                )
            },
            args: "(1, 2, false)",
        },
        Case {
            name: "add_account",
            setup: |_| {},
            register: probe!(add_account, (), (), |a| (
                a.player, a.amount, a.reward, a.track
            )),
            run: |w| {
                let player = w.t.players.get_mut(&P).expect("the player");
                player::money::add_account(
                    player,
                    &mut w.eng,
                    &w.t.ids,
                    P,
                    800,
                    RewardType::IntoGame,
                    true,
                    &w.t.hooks,
                )
            },
            args: "(1, 800, 12, true)",
        },
    ]);
}

#[test]
fn spawn_hooks() {
    check_void(&[
        Case {
            name: "player_spawn",
            setup: |_| {},
            register: probe!(player_spawn, (), (), |a| a.player),
            run: |w| {
                let t = &mut w.t;
                player::spawn::spawn(
                    &mut w.eng,
                    &t.ids,
                    P,
                    &mut t.players,
                    &mut w.game,
                    &mut t.rules,
                    &t.hooks,
                )
            },
            args: "1",
        },
        Case {
            name: "round_respawn",
            setup: |_| {},
            register: probe!(round_respawn, (), (), |a| a.player),
            run: |w| {
                let t = &mut w.t;
                player::spawn::round_respawn(
                    &mut w.eng,
                    &t.ids,
                    P,
                    &mut t.players,
                    &mut w.game,
                    &mut t.rules,
                    &t.hooks,
                )
            },
            args: "1",
        },
        Case {
            name: "give_default_items",
            setup: |_| {},
            register: probe!(give_default_items, (), (), |a| a.player),
            run: |w| {
                weapons::inventory::give_default_items(
                    &mut w.game,
                    &mut w.t.actors(),
                    &mut w.eng,
                    P,
                    Some(Team::CounterTerrorist),
                )
            },
            args: "1",
        },
        Case {
            name: "spawn_equip",
            setup: |_| {},
            register: probe!(spawn_equip, (), (), |a| a.player),
            run: |w| {
                weapons::inventory::on_spawn_equip(&mut w.game, &mut w.t.actors(), &mut w.eng, P)
            },
            args: "1",
        },
        Case {
            name: "set_spawn_protection",
            setup: |_| {},
            register: probe!(set_spawn_protection, (), (), |a| (a.player, a.seconds)),
            run: |w| {
                let player = w.t.players.get_mut(&P).expect("the player");
                player::protection::set(&mut w.eng, &w.t.ids, P, player, 3.0, &w.t.hooks)
            },
            args: "(1, 3.0)",
        },
        Case {
            name: "remove_spawn_protection",
            setup: |w| {
                let player = w.t.players.get_mut(&P).expect("the player");
                player::protection::set(&mut w.eng, &w.t.ids, P, player, 3.0, &w.t.hooks);
            },
            register: probe!(remove_spawn_protection, (), (), |a| a.player),
            run: |w| {
                let player = w.t.players.get_mut(&P).expect("the player");
                player::protection::remove(&mut w.eng, &w.t.ids, P, player, &w.t.hooks)
            },
            args: "1",
        },
    ]);
}

#[test]
fn death_and_pain_hooks() {
    check_void(&[
        Case {
            name: "set_animation",
            setup: |w| w.eng.ent_mut(P).expect("an edict").modelindex = 1,
            register: probe!(set_animation, (), (), |a| (a.player, a.anim)),
            run: |w| {
                let anim = &mut w.t.players.get_mut(&P).expect("the player").anim;
                let (die, hit) = (PlayerAnim::Die, Hit::default());
                player::anim::set_animation(&mut w.bots, &mut w.eng, anim, P, die, &hit, &w.t.hooks)
            },
            args: "(1, 4)",
        },
        Case {
            name: "pain",
            setup: |_| {},
            register: probe!(pain, (), (), |a| (a.player, a.hitgroup, a.has_armor)),
            run: |w| {
                let vest = ArmorType::Vest;
                combat::damage::pain(&mut w.eng, P, vest, 2, true, &w.t.hooks)
            },
            args: "(1, 2, true)",
        },
        Case {
            name: "death_sound",
            setup: |_| {},
            register: probe!(death_sound, (), (), |a| a.player),
            run: |w| combat::killed::death_sound(&mut w.eng, P, &w.t.hooks),
            args: "1",
        },
        Case {
            name: "disappear",
            setup: |_| {},
            register: probe!(disappear, (), (), |a| a.player),
            run: |w| combat::killed::disappear(&mut w.game, &mut w.t.actors(), &mut w.eng, P),
            args: "1",
        },
        Case {
            name: "player_death_think",
            setup: |w| {
                let v = w.eng.ent_mut(P).expect("an edict");
                v.flags = crate::consts::FL_ONGROUND;
                v.velocity = [100.0, 0.0, 0.0];
            },
            register: probe!(player_death_think, (), (), |a| a.player),
            run: |w| {
                player::death::player_death_think(&mut w.game, &mut w.t.actors(), &mut w.eng, P)
            },
            args: "1",
        },
        Case {
            name: "take_damage_impulse",
            setup: |w| w.eng.ent_mut(OTHER).expect("an edict").origin = [64.0, 0.0, 0.0],
            register: probe!(take_damage_impulse, (), (), |a| (
                a.player,
                a.attacker,
                a.knockback,
                a.velocity_modifier
            )),
            run: |w| {
                let actors = &mut w.t.actors();
                combat::damage::take_damage_impulse(&mut w.eng, actors, P, OTHER, 90.0, 0.5)
            },
            args: "(1, 7, 90.0, 0.5)",
        },
        Case {
            name: "check_time_based_damage",
            setup: |w| w.player().hud.damage_type = crate::consts::DMG_PARALYZE,
            register: probe!(check_time_based_damage, (), (), |a| a.player),
            run: |w| {
                let actors = &mut w.t.actors();
                player::time_damage::check_time_based_damage(&mut w.game, actors, &mut w.eng, P)
            },
            args: "1",
        },
        Case {
            name: "blind",
            setup: |_| {},
            register: probe!(blind, (), (), |a| (
                a.player, a.duration, a.hold, a.fade, a.alpha
            )),
            run: |w| {
                let player = w.t.players.get_mut(&P).expect("the player");
                player.blind(&mut w.eng, &w.t.hooks, P, 100.0, 1.0, 2.0, 3.0, 200)
            },
            args: "(1, 1.0, 2.0, 3.0, 200)",
        },
        Case {
            name: "player_blind",
            setup: |_| {},
            register: probe!(player_blind, (), (), |a| (
                a.player,
                a.attacker,
                a.fade_time,
                a.fade_hold,
                a.alpha
            )),
            run: |w| {
                combat::flash::player_blind(
                    &mut w.bots,
                    &mut w.t.actors(),
                    &mut w.eng,
                    (P, Some(OTHER)),
                    (100.0, 100.0),
                    3.0,
                    1.0,
                    255,
                )
            },
            args: "(1, Some(7), 3.0, 1.0, 255)",
        },
        Case {
            name: "set_user_info_model",
            setup: |_| {},
            register: probe!(set_user_info_model, (), (), |a| (
                a.player,
                a.model.to_string()
            )),
            run: |w| {
                player::death::set_client_user_info_model(
                    &mut w.eng,
                    P,
                    "urban",
                    Some("leet"),
                    &w.t.hooks,
                )
            },
            args: "(1, \"leet\")",
        },
    ]);
    check_result(
        Case {
            name: "set_user_info_name",
            setup: |_| {},
            register: probe!(set_user_info_name, false, false, |a| (
                a.player,
                a.name.to_string()
            )),
            run: |w| {
                let player = w.t.players.get_mut(&P).expect("the player");
                let (eng, ids) = (&mut w.eng, &w.t.ids);
                player::set_client_user_info_name(eng, ids, P, player, "new", &w.t.hooks)
            },
            args: "(1, \"new\")",
        },
        false,
        false,
    );
}

#[test]
fn team_and_join_hooks() {
    check_void(&[
        Case {
            name: "make_vip",
            setup: |_| {},
            register: probe!(make_vip, (), (), |a| a.player),
            run: |w| {
                let t = &mut w.t;
                t.rules.make_vip(&mut w.eng, &mut t.players, P, &t.hooks)
            },
            args: "1",
        },
        Case {
            name: "get_into_game",
            setup: |w| w.player().joining = Joining::GetIntoGame,
            register: probe!(get_into_game, (), (), |a| a.player),
            run: |w| {
                let t = &mut w.t;
                player::join::get_into_game(
                    &mut t.players,
                    &mut t.rules,
                    &mut w.eng,
                    &t.ids,
                    P,
                    &mut w.game,
                    &t.hooks,
                )
            },
            args: "1",
        },
        Case {
            name: "switch_team",
            setup: |_| {},
            register: probe!(switch_team, (), (), |a| a.player),
            run: |w| {
                let t = &mut w.t;
                t.rules
                    .switch_team(&mut w.eng, &t.ids, &mut w.bots, &mut t.players, P, &t.hooks)
            },
            args: "1",
        },
        Case {
            name: "joining_think",
            setup: |w| w.player().joining = Joining::ShowLText,
            register: probe!(joining_think, (), (), |a| a.player),
            run: |w| {
                let player = w.t.players.get_mut(&P).expect("the player");
                player::join::joining_think(player, &mut w.eng, &w.t.ids, P, &w.t.hooks)
            },
            args: "1",
        },
        Case {
            name: "drop_idle_player",
            setup: |w| {
                w.eng.cvar_register("mp_autokick", "1", 0);
                w.eng.user_ids.insert(P, 3);
            },
            register: probe!(drop_idle_player, (), (), |a| (
                a.player,
                a.reason.to_string()
            )),
            run: |w| {
                let player = &w.t.players[&P];
                player::think::drop_idle_player(&mut w.eng, &w.t.ids, P, player, &w.t.hooks)
            },
            args: "(1, \"Player idle\")",
        },
        Case {
            name: "choose_appearance",
            setup: |w| w.player().joining = Joining::PickingTeam,
            register: probe!(choose_appearance, (), (), |a| (a.player, a.slot)),
            run: |w| {
                let t = &mut w.t;
                player::join::choose_appearance(
                    &w.game,
                    &mut t.players,
                    &mut w.eng,
                    &t.ids,
                    P,
                    &mut t.rules,
                    1,
                    &t.hooks,
                )
            },
            args: "(1, 1)",
        },
    ]);
    check_result(
        Case {
            name: "choose_team",
            setup: |w| {
                let player = w.player();
                player.team = None;
                player.joining = Joining::ShowTeamSelect;
            },
            register: probe!(choose_team, false, false, |a| (a.player, a.slot)),
            run: |w| {
                let t = &mut w.t;
                let ctx = player::join::JoinCtx {
                    spawns: &[],
                    name: "p",
                    hooks: &t.hooks,
                    skip_menu: false,
                };
                player::join::choose_team(
                    &mut w.game,
                    &mut t.players,
                    &mut w.eng,
                    &t.ids,
                    P,
                    &mut t.rules,
                    &ctx,
                    1,
                    &t.hooks,
                )
            },
            args: "(1, 1)",
        },
        false,
        false,
    );
    check_result(
        Case {
            name: "make_bomber",
            setup: |_| {},
            register: probe!(make_bomber, false, false, |a| a.player),
            run: |w| {
                let t = &mut w.t;
                crate::multiplay::carrier::make_bomber(
                    &mut w.game,
                    &mut w.eng,
                    &t.ids,
                    &mut t.rules,
                    &mut t.players,
                    OTHER,
                    &t.hooks,
                )
            },
            args: "7",
        },
        false,
        false,
    );
    // A question only: nothing changes, so the three answers show the chain.
    let can_switch = Case {
        name: "can_switch_team",
        setup: |_| {},
        register: probe!(can_switch_team, false, false, |a| (a.player, a.team)),
        run: |w| {
            let player = &w.t.players[&P];
            let team = Team::CounterTerrorist;
            w.t.rules
                .can_switch_team(&mut w.eng, &w.t.hooks, P, player, team)
        },
        args: "(1, 2)",
    };
    assert_eq!(play(&can_switch, Mode::Watch), (true, false));
    assert_eq!(play(&can_switch, Mode::Block), (false, false));
    assert_eq!(play(&can_switch, Mode::Replace), (false, false));
}

#[test]
fn spawn_point_hook() {
    check_result(
        Case {
            name: "select_spawn_point",
            setup: |w| {
                w.spot(3, 30.0);
                w.spot(4, 40.0);
            },
            register: probe!(select_spawn_point, 0, 4, |a| a.player),
            run: |w| {
                let actors = &mut w.t.actors();
                let team = Some(Team::CounterTerrorist);
                player::join::entselect_spawn_point(&mut w.game, actors, &mut w.eng, P, team, true)
                    .map(|(spot, origin, _)| (spot, origin[0]))
            },
            args: "1",
        },
        None,
        Some((4, 40.0)),
    );
}

/// Puts P in observer `mode`.
fn observing(w: &mut World, mode: i32) {
    w.eng.ent_mut(P).expect("an edict").iuser1 = mode;
    w.player().observer_locked = true;
    w.player().can_switch_observer_modes = true;
}

#[test]
fn client_hooks() {
    check_void(&[
        Case {
            name: "reset_max_speed",
            setup: |_| {},
            register: probe!(reset_max_speed, (), (), |a| a.player),
            run: |w| {
                let t = &mut w.t;
                let player = t.players.get(&P).expect("the player");
                player::spawn::reset_max_speed(&mut w.eng, P, player, &t.rules, &t.hooks)
            },
            args: "1",
        },
        Case {
            name: "precache",
            setup: |_| {},
            register: probe!(precache, (), (), |a| a.player),
            run: |w| {
                let player = w.t.players.get_mut(&P).expect("the player");
                player.hud.precache(&mut w.eng, P, &w.t.hooks)
            },
            args: "1",
        },
        Case {
            name: "update_client_data",
            setup: |_| {},
            register: probe!(update_client_data, (), (), |a| a.player),
            run: |w| {
                player::client_update::update_client_data(
                    &mut w.game,
                    &mut w.t.actors(),
                    &mut w.eng,
                    P,
                )
            },
            args: "1",
        },
        Case {
            name: "impulse_commands",
            setup: |w| w.eng.ent_mut(P).expect("an edict").impulse = 99,
            register: probe!(impulse_commands, (), (), |a| a.player),
            run: |w| {
                player::impulse::impulse_commands(&mut w.game, &mut w.t.actors(), &mut w.eng, P)
            },
            args: "1",
        },
    ]);
}

#[test]
fn observer_hooks() {
    check_void(&[
        Case {
            name: "start_observer",
            setup: |_| {},
            register: probe!(start_observer, (), (), |a| (a.player, a.position, a.angles)),
            run: |w| {
                let t = &mut w.t;
                let start = player::death::ObserverStart {
                    origin: [1.0, 2.0, 3.0],
                    angles: [0.0, 90.0, 0.0],
                };
                player::death::start_observer(
                    &mut w.game,
                    &mut t.players,
                    &t.rules,
                    &mut w.eng,
                    &t.ids,
                    P,
                    start,
                    false,
                    &t.hooks,
                )
            },
            args: "(1, [1.0, 2.0, 3.0], [0.0, 90.0, 0.0])",
        },
        Case {
            name: "start_death_cam",
            setup: |w| w.eng.ent_mut(P).expect("an edict").view_ofs = [0.0, 0.0, 17.0],
            register: probe!(start_death_cam, (), (), |a| a.player),
            run: |w| {
                let t = &mut w.t;
                player::death::start_death_cam(
                    &mut w.game,
                    &mut t.players,
                    &t.rules,
                    &mut w.eng,
                    &t.ids,
                    P,
                    &t.hooks,
                )
            },
            args: "1",
        },
        Case {
            name: "observer_set_mode",
            setup: |w| observing(w, 0),
            register: probe!(observer_set_mode, (), (), |a| (a.player, a.mode)),
            run: |w| {
                let t = &mut w.t;
                player::observer::set_mode(&mut t.players, &mut w.eng, &t.ids, P, 3, &t.hooks)
            },
            args: "(1, 3)",
        },
        Case {
            name: "observer_find_next_player",
            setup: |w| observing(w, 2),
            register: probe!(observer_find_next_player, (), (), |a| (
                a.player, a.reverse, a.by_name, a.name
            )),
            run: |w| {
                let t = &mut w.t;
                player::observer::find_next_player(
                    &mut t.players,
                    &mut w.eng,
                    &t.ids,
                    P,
                    true,
                    None,
                    &t.hooks,
                )
            },
            args: "(1, true, false, \"\")",
        },
        Case {
            name: "observer_think",
            setup: |w| observing(w, 2),
            register: probe!(observer_think, (), (), |a| a.player),
            run: |w| {
                let t = &mut w.t;
                player::observer::think(
                    &mut t.players,
                    &mut w.eng,
                    &t.ids,
                    &w.game.weapons,
                    P,
                    &t.hooks,
                )
            },
            args: "1",
        },
        Case {
            name: "update_status_bar",
            setup: |w| {
                w.eng.trace_results.push(TraceResult {
                    fraction: 0.5,
                    hit: OTHER,
                    ..TraceResult::default()
                })
            },
            register: probe!(update_status_bar, (), (), |a| a.player),
            run: |w| {
                let t = &mut w.t;
                let mut player = t.players.remove(&P).expect("the player");
                player::statusbar::update_status_bar_timed(
                    &mut w.eng,
                    &t.ids,
                    P,
                    &mut player,
                    &t.players,
                    &w.game.hostages,
                    &w.game.bots.smokes,
                    &t.hooks,
                );
                // The caller's timer is set whatever the handlers say, as in the original.
                assert!(player.next_sbar_update_time > 100.0);
                player.next_sbar_update_time = 0.0;
                t.players.insert(P, player);
            },
            args: "1",
        },
    ]);
}

/// A hook that only answers: the answer watched, blocked and replaced.
fn check_query<R: PartialEq + std::fmt::Debug>(case: Case<R>, answers: [R; 3]) {
    for (mode, answer) in [Mode::Watch, Mode::Block, Mode::Replace]
        .into_iter()
        .zip(answers)
    {
        assert_eq!(play(&case, mode).0, answer, "{} {mode:?}", case.name);
    }
}

#[test]
fn observer_query_hooks() {
    check_query(
        Case {
            name: "observer_is_valid_target",
            setup: |_| {},
            register: probe!(observer_is_valid_target, None, Some(9), |a| (
                a.player,
                a.index,
                a.same_team
            )),
            run: |w| {
                let t = &w.t;
                let index = i32::from(OTHER);
                player::observer::is_valid_target(&t.players, &mut w.eng, P, index, false, &t.hooks)
            },
            args: "(1, 7, false)",
        },
        [Some(OTHER), None, Some(9)],
    );
    check_query(
        Case {
            name: "get_force_camera",
            setup: |w| {
                w.eng.cvar_register("mp_forcecamera", "1", 0);
            },
            register: probe!(get_force_camera, 0, 2, |a| a.player),
            run: |w| player::observer::get_force_camera(&mut w.eng, P, &w.t.hooks),
            args: "1",
        },
        [1, 0, 2],
    );
}

/// A flash has two sight lines for each player it may blind: to the player, then back from it
/// with what the first one hit ignored.
#[test]
fn radius_flash_trace_line_hook() {
    let run = |mode: Mode| {
        let mut w = World::new();
        w.eng.ent_mut(OTHER).expect("an edict").takedamage = crate::consts::DAMAGE_NO;
        let v = w.eng.ent_mut(P).expect("an edict");
        v.classname = "player".to_string();
        v.origin = [100.0, 0.0, 0.0];
        let log = Log::default();
        let seen = log.clone();
        w.t.hooks
            .radius_flash_trace_line
            .on_pre(PRIORITY_DEFAULT, move |_, _, a| {
                seen.lock().expect("the log").push(format!(
                    "{:?}",
                    (a.player, a.inflictor, a.attacker, a.start, a.end)
                ));
                let wall = TraceResult::default();
                status(mode, wall, wall)
            });
        combat::flash::radius_flash(
            &mut w.bots,
            &mut w.t.actors(),
            &mut w.eng,
            [0.0; 3],
            (5, Some(OTHER)),
            4.0,
        );
        let lines = log.lock().expect("the log").clone();
        (lines, w.player().blind_start_time != 0.0)
    };
    let there = "(1, 5, Some(7), [0.0, 0.0, 1.0], [100.0, 0.0, 0.0])";
    let back = "(1, 0, Some(7), [100.0, 0.0, 0.0], [0.0, 0.0, 1.0])";
    assert_eq!(run(Mode::Watch), (vec![there.into(), back.into()], true));
    assert_eq!(run(Mode::Block), (vec![there.into()], false));
    assert_eq!(run(Mode::Replace), (vec![there.into()], false));
}

/// PlayerRelationship, which asks IsPlayer of the attacker, is called only where mp_team_flash
/// spares somebody.
#[test]
fn a_flash_with_team_flash_on_asks_no_relationship() {
    let mut w = World::new();
    w.eng.ent_mut(OTHER).expect("an edict").takedamage = crate::consts::DAMAGE_NO;
    let v = w.eng.ent_mut(P).expect("an edict");
    v.classname = "player".to_string();
    v.origin = [100.0, 0.0, 0.0];
    w.eng.cvar_register("mp_team_flash", "1", 0);
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = log.clone();
    w.t.hooks
        .is_player
        .on_pre(PRIORITY_DEFAULT, move |_, _, a| {
            seen.lock().expect("the log").push(a.ent);
            Status::Ignored
        });
    let mut actors = w.t.actors();
    combat::flash::radius_flash(
        &mut w.bots,
        &mut actors,
        &mut w.eng,
        [0.0; 3],
        (5, Some(OTHER)),
        4.0,
    );
    // The one question about the attacker is RecordDamage's.
    assert_eq!(*log.lock().expect("the log"), [P, OTHER]);
}

/// For a hook whose original does more than the world shows by itself, or runs inside a
/// larger function: a block leaves a world that differs from the one a watcher sees.
fn check_differs(cases: &[Case<String>]) {
    for case in cases {
        let (watched, changed) = play(case, Mode::Watch);
        assert!(changed, "{} does nothing", case.name);
        let (blocked, _) = play(case, Mode::Block);
        assert_ne!(watched, blocked, "{} is not blocked", case.name);
    }
}

fn pre_think(w: &mut World, button: i32) -> String {
    let v = w.eng.ent_mut(P).expect("an edict");
    v.button = button;
    v.flags |= crate::consts::FL_ONGROUND;
    let mut actors = w.t.actors();
    player::think::pre_think(&mut w.game, &mut actors, &mut w.eng, P, "p");
    w.snapshot()
}

#[test]
fn jump_and_duck_hooks() {
    check_differs(&[
        Case {
            name: "player_jump",
            // On a train, whose speed a jump takes over.
            setup: |w| {
                let train = w.eng.ent_mut(6).expect("an edict");
                train.classname = "func_train".to_string();
                train.velocity = [50.0, 0.0, 0.0];
                w.eng.ent_mut(P).expect("an edict").groundentity = Some(6);
            },
            register: probe!(player_jump, (), (), |a| a.player),
            run: |w| pre_think(w, crate::consts::IN_JUMP),
            args: "1",
        },
        Case {
            name: "player_duck",
            setup: |w| w.eng.ent_mut(P).expect("an edict").modelindex = 1,
            register: probe!(player_duck, (), (), |a| a.player),
            run: |w| pre_think(w, crate::consts::IN_DUCK),
            args: "1",
        },
    ]);
}

#[test]
fn radio_menu_and_hint_hooks() {
    check_void(&[
        Case {
            name: "player_radio",
            setup: |_| {},
            register: probe!(player_radio, (), (), |a| (
                a.player,
                a.msg_id,
                a.msg_verbose,
                a.pitch,
                a.show_icon
            )),
            run: |w| {
                let voice = player::radio::Voice {
                    pitch: 100,
                    shows_icon: true,
                };
                player::radio::radio(
                    &w.t.hooks,
                    &w.game,
                    &w.t.players,
                    &w.t.ids,
                    &mut w.eng,
                    P,
                    ("%!MRAD_GO", Some("#Go_go_go")),
                    voice,
                )
            },
            args: "(1, \"%!MRAD_GO\", Some(\"#Go_go_go\"), 100, true)",
        },
        Case {
            name: "show_menu",
            setup: |_| {},
            register: probe!(show_menu, (), (), |a| (
                a.player,
                a.bits,
                a.time,
                a.need_more,
                a.text
            )),
            run: |w| player::hud::show_menu(&w.t.hooks, &mut w.eng, &w.t.ids, P, 3, 5, 0, "#Menu"),
            args: "(1, 3, 5, 0, \"#Menu\")",
        },
        Case {
            name: "show_vgui_menu",
            setup: |_| {},
            register: probe!(show_vgui_menu, (), (), |a| (
                a.player, a.menu, a.bits, a.old_menu
            )),
            run: |w| {
                player::hud::show_vgui_menu(
                    &w.t.hooks, &mut w.eng, &w.t.ids, P, true, 2, 3, "#Team",
                )
            },
            args: "(1, 2, 3, \"#Team\")",
        },
    ]);
    check_result(
        Case {
            name: "hint_message_ex",
            setup: |w| w.player().show_hints = true,
            register: probe!(hint_message_ex, true, false, |a| (
                a.player,
                a.text,
                a.duration,
                a.display_if_dead,
                a.is_override
            )),
            run: |w| {
                let player = w.t.players.get_mut(&P).expect("the player");
                player::hint::hint_message_ex(
                    &w.t.hooks, &mut w.eng, P, player, "#Hint", 6.0, false, true,
                )
            },
            args: "(1, \"#Hint\", 6.0, false, true)",
        },
        true,
        false,
    );
}

/// A gib that [`crate::gib::gib_spawn`] made.
fn a_gib(w: &mut World) -> u16 {
    crate::gib::gib_spawn(&w.t.hooks, &mut w.game, &mut w.eng, "models/hgibs.mdl")
        .expect("a free edict")
}

#[test]
fn animation_and_gib_hooks() {
    check_void(&[
        Case {
            name: "reset_sequence_info",
            setup: |_| {},
            register: probe!(reset_sequence_info, (), (), |a| a.entity),
            run: |w| {
                let player = w.t.players.get_mut(&P).expect("the player");
                player::anim::reset_sequence_info(&w.t.hooks, &mut w.eng, &mut player.anim, P)
            },
            args: "1",
        },
        Case {
            name: "spawn_random_gibs",
            setup: |_| {},
            register: probe!(spawn_random_gibs, (), (), |a| (a.victim, a.count, a.human)),
            run: |w| crate::gib::spawn_random_gibs(&w.t.hooks, &mut w.game, &mut w.eng, P, 2),
            args: "(1, 2, true)",
        },
        Case {
            name: "gib_bounce_touch",
            setup: |w| {
                let v = w.eng.ent_mut(5).expect("an edict");
                v.flags = crate::consts::FL_ONGROUND;
                v.velocity = [100.0, 0.0, 0.0];
            },
            register: probe!(gib_bounce_touch, (), (), |a| (a.gib, a.other)),
            run: |w| crate::gib::bounce_gib_touch(&w.t.hooks, &mut w.game, &mut w.eng, 5, 0),
            args: "(5, 0)",
        },
    ]);
    let spawned = |w: &mut World| {
        a_gib(w);
        w.snapshot()
    };
    check_differs(&[Case {
        name: "gib_spawn",
        setup: |_| {},
        // The first free edict of the double.
        register: probe!(gib_spawn, (), (), |a| a.model),
        run: spawned,
        args: "\"models/hgibs.mdl\"",
    }]);
    check_result(
        Case {
            name: "spawn_head_gib",
            setup: |_| {},
            register: probe!(spawn_head_gib, None, Some(9), |a| a.victim),
            run: |w| crate::gib::spawn_head_gib(&w.t.hooks, &mut w.game, &mut w.eng, P).map(|_| 9),
            args: "1",
        },
        None,
        Some(9),
    );
}

#[test]
fn gib_wait_till_land_hook() {
    for mode in [Mode::Watch, Mode::Block] {
        let mut w = World::new();
        let gib = a_gib(&mut w);
        let log = Log::default();
        let register = probe!(gib_wait_till_land, (), (), |a| a.gib);
        register(&mut w.t.hooks, mode, log.clone());
        w.eng.set_time(101.0);
        let before = w.snapshot();
        crate::gib::gib_think(&w.t.hooks, &mut w.game, &mut w.eng, gib);
        assert_eq!(*log.lock().expect("the log"), [gib.to_string()]);
        assert_eq!(w.snapshot() != before, mode == Mode::Watch, "{mode:?}");
    }
}

#[test]
fn bot_manager_on_event_hook() {
    use crate::bots::events::Deed;
    for mode in [Mode::Watch, Mode::Block] {
        let mut w = World::new();
        let log = Log::default();
        let register = probe!(bot_manager_on_event, (), (), |a| (
            a.event, a.entity, a.other
        ));
        register(&mut w.t.hooks, mode, log.clone());
        let player = w.t.players.get(&OTHER).expect("a player").clone();
        w.bots.meet(OTHER, &player, None);
        let deed = Deed::Silent {
            event: 5,
            other: Some(P),
        };
        w.bots.on_player_event(&w.t.hooks, &mut w.eng, P, deed);
        assert_eq!(*log.lock().expect("the log"), ["(5, Some(1), Some(1))"]);
    }
}

#[test]
fn use_entity_hook() {
    check_void(&[Case {
        name: "use_entity",
        setup: |w| w.game.set_kind(3, crate::kind::Kind::FuncWall),
        register: probe!(use_entity, (), (), |a| (
            a.ent,
            a.activator,
            a.caller,
            a.use_type,
            a.value
        )),
        run: |w| {
            let mut actors = w.t.actors();
            crate::fire::use_entity(
                &mut w.game,
                &mut actors,
                &mut w.eng,
                3,
                Some(P),
                None,
                crate::kind::UseType::Toggle,
            );
        },
        args: "(3, Some(1), None, 3, 0.0)",
    }]);
}

/// Spawn writes m_iFOV and m_iClientFOV before GetPlayerSpawnSpot, so the field of view of a player
/// whom the spot's target kills stays 0.
#[test]
fn a_player_killed_by_the_spawn_point_keeps_no_field_of_view() {
    let mut w = World::new();
    // Without the equipment of OnSpawnEquip, whose deploy sets the field of view again.
    w.t.hooks
        .spawn_equip
        .on_pre(PRIORITY_DEFAULT, |_, _, _| Status::Supercede(()));
    let spot = [
        ("classname", "info_player_start"),
        ("origin", "4000 0 0"),
        ("target", "trap"),
    ];
    let trap = [
        ("classname", "game_player_hurt"),
        ("targetname", "trap"),
        ("dmg", "500"),
    ];
    for (ent, keys) in [(9, &spot), (10, &trap)] {
        let keys = keys.map(|(k, v)| (k.to_string(), v.to_string()));
        for (k, v) in &keys {
            crate::entvars::apply(&mut w.eng, ent, k, v);
        }
        assert!(crate::factory::spawn(
            &Default::default(),
            &mut w.game,
            &mut w.eng,
            ent,
            &keys
        ));
    }
    player::spawn::spawn(
        &mut w.eng,
        &w.t.ids,
        P,
        &mut w.t.players,
        &mut w.game,
        &mut w.t.rules,
        &w.t.hooks,
    );
    assert!(w.eng.ent(P).expect("the player").health <= 0.0, "killed");
    let hud = &w.t.players[&P].hud;
    assert_eq!((hud.fov, hud.client_fov), (0, 0));
}
