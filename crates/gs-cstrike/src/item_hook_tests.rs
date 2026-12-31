//! The item and buying hooks. For each: a handler sees one call with the arguments below,
//! Supercede leaves the world as it was, and Override replaces a result. The last tests go in
//! through what a client does: the buy commands and menus, `drop`, and a touch.

use std::sync::{Arc, Mutex};

use gs_hooks::surface::{CvarRef, EngineApi, GameDll};
use gs_hooks::{CombatHooks, Status, PRIORITY_DEFAULT};

use crate::actors::Actors;
use crate::buy::tests::{enter_zone, join, map_with};
use crate::double::Double;
use crate::multiplay::carrier;
use crate::player::{shield, Team, FL_ONGROUND};
use crate::weapons::{ammo, inventory};
use crate::{restrict, weaponbox, Game};

pub(crate) const P: u16 = 1;

pub(crate) struct World {
    pub(crate) game: Game,
    pub(crate) eng: Double,
    /// The item the setup made for the case.
    pub(crate) item: u16,
}

/// A CT with money in the buy zone.
pub(crate) fn world() -> World {
    world_on(false)
}

/// The same on a map with a bomb target when `bomb_target` is set.
pub(crate) fn world_on(bomb_target: bool) -> World {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    map_with(&mut game, &mut eng, "2", bomb_target);
    // With VGUI menus off the client picks from the old menus by menuselect.
    let info = "\\name\\bob\\_vgui_menus\\0\\";
    assert!(game.client_user_info_changed(&mut eng, P, info).is_none());
    join(&mut game, &mut eng, "2");
    enter_zone(&mut game, &mut eng, 2.0);
    game.players.get_mut(&P).expect("the player").account = 16000;
    World { game, eng, item: 0 }
}

impl World {
    pub(crate) fn give(&mut self, classname: &str) -> u16 {
        let game = &mut self.game;
        inventory::give_named_item(
            &mut game.state,
            &mut self.eng,
            &game.ids,
            &game.rules,
            &mut game.players,
            P,
            classname,
            game.combat_hooks.get_mut().expect("the hooks"),
        )
        .expect("the item is given")
    }

    /// The AK-47 in hand, with its reserve at `rounds`.
    pub(crate) fn ak47(&mut self, rounds: i32) {
        self.item = self.give("weapon_ak47");
        assert!(self.game.client_command(&mut self.eng, P, "weapon_ak47"));
        let index = self.game.state.registry.ammo_index(Some("762Nato")) as usize;
        self.game.players.get_mut(&P).expect("the player").ammo[index] = rounds;
    }

    pub(crate) fn hooks(&mut self) -> &CombatHooks {
        self.game.combat_hooks_mut()
    }

    /// The box the game holds.
    pub(crate) fn boxed(&self) -> Option<u16> {
        self.game.state.weaponboxes.keys().next().copied()
    }

    pub(crate) fn command(&mut self, cmd: &str) {
        assert!(self.game.client_command(&mut self.eng, P, cmd), "{cmd}");
    }

    pub(crate) fn snapshot(&self) -> String {
        let edicts: Vec<_> = (0..64).map(|e| self.eng.ent(e)).collect();
        let boxes: Vec<_> = self.game.state.weaponboxes.keys().collect();
        format!(
            "{edicts:?}{:?}{boxes:?}{:?}{:?}{:?}{:?}{:?}{:?}",
            self.game.players,
            self.eng.sent,
            self.eng.sounds,
            self.eng.removed,
            self.eng.trace_lines,
            self.game.state.multi_damage,
            self.game.state.weapons,
        )
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Mode {
    Watch,
    Block,
    Replace,
}

pub(crate) type Log = Arc<Mutex<Vec<String>>>;

pub(crate) fn status<R>(mode: Mode, block: R, replace: R) -> Status<R> {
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

pub(crate) use probe;

pub(crate) struct Case<R> {
    pub(crate) setup: fn(&mut World),
    pub(crate) register: fn(&mut CombatHooks, Mode, Log),
    pub(crate) run: fn(&mut World) -> R,
    /// The one call's arguments, as the probe formats them.
    pub(crate) args: fn(&World) -> String,
}

/// Runs a case under `mode`: the result, and whether the world changed.
pub(crate) fn play<R>(case: &Case<R>, mode: Mode) -> (R, bool) {
    let mut w = world();
    (case.setup)(&mut w);
    w.eng.sent.clear();
    w.eng.sounds.clear();
    let log = Log::default();
    (case.register)(w.game.combat_hooks_mut(), mode, log.clone());
    let expected = (case.args)(&w);
    let before = w.snapshot();
    let result = (case.run)(&mut w);
    assert_eq!(*log.lock().expect("the log"), [expected], "{mode:?}");
    (result, before != w.snapshot())
}

pub(crate) fn check_void(case: Case<()>) {
    assert!(play(&case, Mode::Watch).1, "does nothing");
    assert!(!play(&case, Mode::Block).1, "is not blocked");
}

/// As [`check_void`], for a hook with a result: `replaced` is what the override gives.
pub(crate) fn check_result<R: PartialEq + std::fmt::Debug>(case: Case<R>, blocked: R, replaced: R) {
    assert!(play(&case, Mode::Watch).1, "does nothing");
    let (result, changed) = play(&case, Mode::Block);
    assert!(!changed, "is not blocked");
    assert_eq!(result, blocked);
    let (result, changed) = play(&case, Mode::Replace);
    assert!(changed, "skips the original on override");
    assert_eq!(result, replaced);
}

/// For a hook whose original only answers: `natural` without a handler, then `other` both as a
/// block and as an override.
pub(crate) fn check_query<R: PartialEq + std::fmt::Debug + Copy>(
    case: Case<R>,
    natural: R,
    blocked: R,
    replaced: R,
) {
    assert_eq!(play(&case, Mode::Watch).0, natural);
    assert_eq!(play(&case, Mode::Block).0, blocked);
    assert_eq!(play(&case, Mode::Replace).0, replaced);
}

/// The AK-47 made and taken away again, so that it can be added.
fn loose_ak47(w: &mut World) {
    w.ak47(0);
    let game = &mut w.game;
    let player = game.players.get_mut(&P).expect("the player");
    assert!(inventory::remove_player_item(
        &mut game.state,
        &mut w.eng,
        &game.rules,
        P,
        player,
        w.item,
        &Default::default(),
    ));
}

#[test]
fn add_and_remove_player_item() {
    check_result(
        Case {
            setup: loose_ak47,
            register: probe!(add_player_item, false, false, |a| (a.player, a.item)),
            run: |w| {
                let game = &mut w.game;
                let hooks = game.combat_hooks.get_mut().expect("the hooks");
                let player = game.players.get_mut(&P).expect("the player");
                inventory::add_player_item(
                    &mut game.state,
                    &mut w.eng,
                    &game.ids,
                    &game.rules,
                    P,
                    player,
                    w.item,
                    hooks,
                )
            },
            args: |w| format!("(1, {})", w.item),
        },
        false,
        false,
    );
    check_result(
        Case {
            setup: |w| w.ak47(0),
            register: probe!(remove_player_item, false, false, |a| (a.player, a.item)),
            run: |w| {
                let game = &mut w.game;
                let hooks = game.combat_hooks.get_mut().expect("the hooks");
                let player = game.players.get_mut(&P).expect("the player");
                inventory::remove_player_item(
                    &mut game.state,
                    &mut w.eng,
                    &game.rules,
                    P,
                    player,
                    w.item,
                    hooks,
                )
            },
            args: |w| format!("(1, {})", w.item),
        },
        false,
        false,
    );
}

#[test]
fn give_ammo_item_and_shield() {
    check_result(
        Case {
            setup: |w| w.ak47(0),
            register: probe!(give_ammo, -1, 99, |a| (a.player, a.count, a.name, a.max)),
            run: |w| {
                let game = &mut w.game;
                let hooks = game.combat_hooks.get_mut().expect("the hooks");
                let player = game.players.get_mut(&P).expect("the player");
                ammo::give_ammo(
                    &game.state.registry,
                    &mut w.eng,
                    &game.ids,
                    P,
                    player,
                    30,
                    Some("762Nato"),
                    90,
                    hooks,
                )
            },
            args: |_| r#"(1, 30, "762Nato", 90)"#.to_string(),
        },
        -1,
        99,
    );
    check_result(
        Case {
            setup: |_| {},
            register: probe!(give_named_item, None, Some(60), |a| (a.player, a.classname)),
            run: |w| {
                let game = &mut w.game;
                let hooks = game.combat_hooks.get_mut().expect("the hooks");
                inventory::give_named_item(
                    &mut game.state,
                    &mut w.eng,
                    &game.ids,
                    &game.rules,
                    &mut game.players,
                    P,
                    "weapon_ak47",
                    hooks,
                )
                .map(|e| if e == 60 { 60 } else { 0 })
            },
            args: |_| r#"(1, "weapon_ak47")"#.to_string(),
        },
        None,
        Some(60),
    );
    check_void(Case {
        setup: |_| {},
        register: probe!(give_shield, (), (), |a| (a.player, a.deploy)),
        run: |w| {
            let game = &mut w.game;
            let hooks = game.combat_hooks.get_mut().expect("the hooks");
            let player = game.players.get_mut(&P).expect("the player");
            shield::give_shield(
                &mut game.state,
                &mut w.eng,
                &game.ids,
                &game.rules,
                P,
                player,
                true,
                hooks,
            )
        },
        args: |_| "(1, true)".to_string(),
    });
}

#[test]
fn drops_and_removals() {
    check_result(
        Case {
            setup: |w| w.ak47(0),
            register: probe!(drop_player_item, None, Some(60), |a| (a.player, a.name)),
            run: |w| {
                let game = &mut w.game;
                let hooks = game.combat_hooks.get_mut().expect("the hooks");
                weaponbox::drop_player_item(
                    &mut game.state,
                    &mut w.eng,
                    &game.ids,
                    &mut game.rules,
                    &mut game.players,
                    P,
                    "weapon_ak47",
                    hooks,
                )
                .map(|e| if e == 60 { 60 } else { 0 })
            },
            args: |_| r#"(1, "weapon_ak47")"#.to_string(),
        },
        None,
        Some(60),
    );
    check_result(
        Case {
            setup: |w| {
                let game = &mut w.game;
                let player = game.players.get_mut(&P).expect("the player");
                shield::give_shield(
                    &mut game.state,
                    &mut w.eng,
                    &game.ids,
                    &game.rules,
                    P,
                    player,
                    false,
                    &Default::default(),
                );
            },
            register: probe!(drop_shield, None, Some(60), |a| (a.player, a.deploy)),
            run: |w| {
                let game = &mut w.game;
                let hooks = game.combat_hooks.get_mut().expect("the hooks");
                shield::drop_shield(
                    &mut game.state,
                    &mut w.eng,
                    &game.rules,
                    &mut game.players,
                    P,
                    true,
                    hooks,
                )
                .map(|e| if e == 60 { 60 } else { 0 })
            },
            args: |_| "(1, true)".to_string(),
        },
        None,
        Some(60),
    );
    check_void(Case {
        setup: |w| w.ak47(0),
        register: probe!(remove_all_items, (), (), |a| (a.player, a.remove_suit)),
        run: |w| {
            let game = &mut w.game;
            let mut actors = Actors {
                players: &mut game.players,
                rules: &mut game.rules,
                ids: &game.ids,
                hooks: game.combat_hooks.get_mut().expect("the hooks"),
            };
            inventory::remove_all_items(&mut game.state, &mut actors, &mut w.eng, P, true)
        },
        args: |_| "(1, true)".to_string(),
    });
    check_void(Case {
        setup: |w| {
            w.ak47(0);
            w.command("drop");
        },
        register: probe!(remove_guns, (), (), |_a| ()),
        run: |w| {
            let game = &mut w.game;
            let hooks = game.combat_hooks.get_mut().expect("the hooks");
            weaponbox::remove_guns(&mut game.state, &mut w.eng, hooks)
        },
        args: |_| "()".to_string(),
    });
}

#[test]
fn give_c4() {
    check_result(
        Case {
            setup: |w| {
                w.game.players.get_mut(&P).expect("the player").team = Some(Team::Terrorist);
                w.game.rules.num_t = 1;
            },
            register: probe!(give_c4, None, Some(60), |_a| ()),
            run: |w| {
                let game = &mut w.game;
                let hooks = game.combat_hooks.get_mut().expect("the hooks");
                carrier::give_c4(
                    &mut game.state,
                    &mut w.eng,
                    &game.ids,
                    &mut game.rules,
                    &mut game.players,
                    hooks,
                )
            },
            args: |_| "()".to_string(),
        },
        None,
        Some(60),
    );
}

#[test]
fn item_rules() {
    check_query(
        Case {
            setup: |_| {},
            register: probe!(has_restrict_item, true, true, |a| (
                a.player, a.item, a.kind
            )),
            run: |w| {
                let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
                restrict::has_restrict_item(&mut w.eng, P, 28, 1, hooks)
            },
            args: |_| "(1, 28, 1)".to_string(),
        },
        false,
        true,
        true,
    );
    check_query(
        Case {
            setup: loose_ak47,
            register: probe!(can_have_player_item, false, false, |a| (a.player, a.item)),
            run: |w| {
                let id = w.game.state.weapons.get(w.item).expect("the gun").id;
                let game = &mut w.game;
                let hooks = game.combat_hooks.get_mut().expect("the hooks");
                let player = game.players.get(&P).expect("the player");
                inventory::can_have_player_item(
                    &game.state,
                    &mut w.eng,
                    P,
                    player,
                    w.item,
                    id,
                    hooks,
                )
            },
            args: |w| format!("(1, {})", w.item),
        },
        true,
        false,
        false,
    );
    check_query(
        Case {
            setup: loose_ak47,
            register: probe!(should_switch_weapon, false, false, |a| (a.player, a.item)),
            run: |w| {
                let game = &mut w.game;
                let hooks = game.combat_hooks.get_mut().expect("the hooks");
                let player = game.players.get(&P).expect("the player");
                inventory::should_switch_weapon(&game.state, &mut w.eng, P, player, w.item, hooks)
            },
            args: |w| format!("(1, {})", w.item),
        },
        true,
        false,
        false,
    );
    check_result(
        Case {
            setup: |w| w.ak47(0),
            register: probe!(get_next_best_weapon, false, false, |a| (
                a.player, a.current
            )),
            run: |w| {
                let game = &mut w.game;
                let hooks = game.combat_hooks.get_mut().expect("the hooks");
                let player = game.players.get_mut(&P).expect("the player");
                weaponbox::get_next_best_weapon(
                    &mut game.state,
                    &mut w.eng,
                    &game.rules,
                    P,
                    player,
                    w.item,
                    hooks,
                )
            },
            args: |w| format!("(1, {})", w.item),
        },
        false,
        false,
    );
}

/// The rules' PlayerGotWeapon is empty in multiplayer, so only the call is there to see.
#[test]
fn player_got_weapon_sees_each_new_item() {
    let mut w = world();
    let log = Log::default();
    let register = probe!(player_got_weapon, (), (), |a| (a.player, a.item));
    register(w.game.combat_hooks_mut(), Mode::Watch, log.clone());
    let hooks = w.hooks();
    assert!(!hooks.player_got_weapon.is_empty());
    let item = {
        let game = &mut w.game;
        let hooks = game.combat_hooks.get_mut().expect("the hooks");
        inventory::give_named_item(
            &mut game.state,
            &mut w.eng,
            &game.ids,
            &game.rules,
            &mut game.players,
            P,
            "weapon_ak47",
            hooks,
        )
        .expect("the gun")
    };
    assert_eq!(*log.lock().expect("the log"), [format!("(1, {item})")]);
}

/// DeadPlayerWeapons answers with a GR_PLR_DROP_GUN_* number: 9 drops nothing, 13 the best gun.
#[test]
fn dead_player_weapons() {
    for (mode, code, boxes) in [
        (Mode::Watch, 0, 1),
        (Mode::Block, 9, 0),
        (Mode::Replace, 9, 0),
        (Mode::Block, 1234, 0),
        (Mode::Replace, 7, 2),
    ] {
        let mut w = world();
        w.ak47(0);
        let log = Log::default();
        let seen = log.clone();
        w.game
            .combat_hooks_mut()
            .dead_player_weapons
            .on_pre(PRIORITY_DEFAULT, move |_, _, a| {
                seen.lock().expect("the log").push(a.player.to_string());
                status(mode, code, code)
            });
        let game = &mut w.game;
        let mut actors = Actors {
            players: &mut game.players,
            rules: &mut game.rules,
            ids: &game.ids,
            hooks: game.combat_hooks.get_mut().expect("the hooks"),
        };
        weaponbox::pack_dead_player_items(&mut game.state, &mut actors, &mut w.eng, P);
        assert_eq!(game.state.weaponboxes.len(), boxes, "{mode:?} {code}");
        assert_eq!(*log.lock().expect("the log"), ["1"]);
    }
}

#[test]
fn weaponbox_hooks() {
    // Through the drop command: the box is made of the gun, then takes the gun's model.
    let mut w = world();
    w.ak47(0);
    let log = Log::default();
    let register = probe!(create_weapon_box, None, None, |a| (
        a.item, a.owner, a.model
    ));
    register(w.game.combat_hooks_mut(), Mode::Watch, log.clone());
    let register = probe!(weaponbox_set_model, (), (), |a| (a.weaponbox, a.model));
    register(w.game.combat_hooks_mut(), Mode::Watch, log.clone());
    w.command("drop");
    let bx = w.boxed().expect("a box");
    assert_eq!(
        *log.lock().expect("the log"),
        [
            format!(r#"({}, Some(1), "models/w_ak47.mdl")"#, w.item),
            format!(r#"({bx}, "models/w_ak47.mdl")"#),
        ]
    );

    for mode in [Mode::Block, Mode::Replace] {
        let mut w = world();
        w.ak47(0);
        let register = probe!(create_weapon_box, None, None, |a| a.item);
        register(w.game.combat_hooks_mut(), mode, Log::default());
        w.command("drop");
        // An override runs the original: the box is there, and the answer is the handler's.
        assert_eq!(w.boxed().is_some(), mode == Mode::Replace, "{mode:?}");
    }

    let mut w = world();
    w.ak47(0);
    let register = probe!(weaponbox_set_model, (), (), |a| a.weaponbox);
    register(w.game.combat_hooks_mut(), Mode::Block, Log::default());
    w.command("drop");
    let bx = w.boxed().expect("a box");
    assert_eq!(w.eng.ent(bx).expect("it").model, "models/w_weaponbox.mdl");

    // A model that was never precached is refused.
    let mut w = world();
    w.ak47(0);
    w.game
        .combat_hooks_mut()
        .weaponbox_set_model
        .on_pre(PRIORITY_DEFAULT, |_, _, a| {
            a.model = "models/nothing.mdl";
            Status::Handled
        });
    w.command("drop");
    let bx = w.boxed().expect("a box");
    assert_eq!(w.eng.ent(bx).expect("it").model, "models/w_weaponbox.mdl");
}

/// `buyammo1` buys one clip for the one primary weapon.
#[test]
fn buy_gun_ammo() {
    let case = Case {
        setup: |w| w.ak47(0),
        register: probe!(buy_gun_ammo, false, false, |a| (a.player, a.item, a.blink)),
        run: |w| {
            w.command("buyammo1");
            let index = w.game.state.registry.ammo_index(Some("762Nato")) as usize;
            (money(w), w.game.players[&P].ammo[index])
        },
        args: |w| format!("(1, {}, true)", w.item),
    };
    assert_eq!(play(&case, Mode::Watch).0, (15920, 30));
    assert_eq!(play(&case, Mode::Block).0, (16000, 0));
    assert_eq!(play(&case, Mode::Replace).0, (15920, 30));
}

/// A blocked buy takes no money and gives nothing.
#[test]
fn buy_weapon_and_item() {
    let weapon: Case<i32> = Case {
        setup: |_| {},
        register: probe!(buy_weapon_by_weapon_id, None, None, |a| (
            a.player, a.weapon
        )),
        run: |w| {
            w.command("m4a1");
            money(w)
        },
        args: |_| "(1, 22)".to_string(),
    };
    let item = Case {
        setup: |_| {},
        register: probe!(buy_item, (), (), |a| (a.player, a.slot)),
        run: |w| {
            w.command("vest");
            money(w)
        },
        args: |_| "(1, 1)".to_string(),
    };
    for (case, price) in [(weapon, 3100), (item, 650)] {
        assert_eq!(play(&case, Mode::Watch).0, 16000 - price);
        assert_eq!(play(&case, Mode::Block).0, 16000);
    }
}

/// A handler that answers true for ever does not hold `primammo`.
#[test]
fn an_override_of_true_does_not_loop_primammo() {
    let mut w = world();
    w.ak47(0);
    w.game
        .combat_hooks_mut()
        .buy_gun_ammo
        .on_pre(PRIORITY_DEFAULT, |_, _, _| Status::Supercede(true));
    w.command("primammo");
}

/// Refuses `item` for `kind`, and logs every question.
fn restrict_item(w: &mut World, item: i32, kind: i32) -> Log {
    let log = Log::default();
    let seen = log.clone();
    w.game
        .combat_hooks_mut()
        .has_restrict_item
        .on_pre(PRIORITY_DEFAULT, move |_, _, a| {
            seen.lock()
                .expect("the log")
                .push(format!("({}, {})", a.item, a.kind));
            if (a.item, a.kind) == (item, kind) {
                Status::Supercede(true)
            } else {
                Status::Ignored
            }
        });
    log
}

fn money(w: &World) -> i32 {
    w.game.players[&P].account
}

#[test]
fn a_restricted_item_is_not_bought() {
    for (command, item) in [
        ("m4a1", 22),
        ("vest", restrict::ITEM_KEVLAR),
        ("vesthelm", restrict::ITEM_ASSAULT),
        ("flash", 25),
        ("hegren", 4),
        ("sgren", 9),
        ("nvgs", restrict::ITEM_NVG),
        ("defuser", restrict::ITEM_DEFUSEKIT),
        ("shield", restrict::ITEM_SHIELDGUN),
    ] {
        let mut w = world_on(true);
        let log = restrict_item(&mut w, item, restrict::ITEM_TYPE_BUYING);
        w.command(command);
        assert_eq!(money(&w), 16000, "{command}");
        assert_eq!(
            *log.lock().expect("the log"),
            [format!("({item}, 0)")],
            "{command}"
        );
    }
}

#[test]
fn the_buy_menu_asks_about_the_weapon() {
    let mut w = world();
    let log = restrict_item(&mut w, 26, restrict::ITEM_TYPE_BUYING);
    for cmd in ["buy", "menuselect 1", "menuselect 4"] {
        w.command(cmd);
    }
    // The fourth pistol is the Deagle.
    assert_eq!(*log.lock().expect("the log"), ["(26, 0)"]);
    assert_eq!(money(&w), 16000);
}

/// The armor that BuyItem gives is not asked about as a touch, and a vest on the ground is.
#[test]
fn a_bought_vest_is_worn_and_a_found_one_asks() {
    let mut w = world();
    let log = restrict_item(&mut w, restrict::ITEM_KEVLAR, restrict::ITEM_TYPE_TOUCHED);
    w.command("vest");
    assert_eq!(w.eng.ent(P).expect("the player").armorvalue, 100.0);
    assert_eq!(*log.lock().expect("the log"), ["(33, 0)"]);
    w.eng.ent_mut(P).expect("the player").armorvalue = 0.0;
    w.give("item_kevlar");
    assert_eq!(w.eng.ent(P).expect("the player").armorvalue, 0.0);
    assert_eq!(*log.lock().expect("the log"), ["(33, 0)", "(33, 1)"]);
}

#[test]
fn a_restricted_gun_stays_in_its_box() {
    for refused in [false, true] {
        let mut w = world();
        w.ak47(0);
        w.command("drop");
        let bx = w.boxed().expect("a box");
        w.eng.ent_mut(bx).expect("the box").flags |= FL_ONGROUND;
        let item = if refused { 28 } else { -5 };
        restrict_item(&mut w, item, restrict::ITEM_TYPE_TOUCHED);
        w.game.touch(&mut w.eng, bx, P);
        let held = w.game.players[&P].items[1];
        assert_eq!(held, (!refused).then_some(w.item), "{refused}");
    }
}

#[test]
fn a_restricted_default_weapon_is_not_given() {
    let mut w = world();
    restrict_item(&mut w, 16, restrict::ITEM_TYPE_EQUIPPED);
    w.eng
        .cvar_set_string(CvarRef::Name("mp_ct_default_weapons_secondary"), "usp");
    let game = &mut w.game;
    let mut actors = Actors {
        players: &mut game.players,
        rules: &mut game.rules,
        ids: &game.ids,
        hooks: game.combat_hooks.get_mut().expect("the hooks"),
    };
    let team = Some(Team::CounterTerrorist);
    inventory::give_default_items(&mut game.state, &mut actors, &mut w.eng, P, team);
    assert!(game.players[&P].items[2].is_none());
}

/// What a list still names once the engine has freed an entity would be linked to itself when
/// the edict is used again.
fn free_and_check(w: &mut World, item: u16) {
    w.game.release_entity_private_data(&mut w.eng, item);
    w.eng.remove_entity(item);
    let player = &w.game.players[&P];
    let held = [player.active, player.last];
    assert!(player.items.iter().chain(&held).all(|&i| i != Some(item)));
}

/// A handler answers that the item was not taken, after the game took it.
#[test]
fn an_item_added_against_the_answer_leaves_the_list_when_freed() {
    let mut w = world();
    w.game
        .combat_hooks_mut()
        .add_player_item
        .on_post(PRIORITY_DEFAULT, |_, _, _, _| Status::Override(false));
    let item = w.give("weapon_ak47");
    free_and_check(&mut w, item);
}

/// A handler answers that the item was removed, and it was not.
#[test]
fn an_item_kept_against_the_answer_leaves_the_list_when_freed() {
    let mut w = world();
    let item = w.give("weapon_ak47");
    w.game
        .combat_hooks_mut()
        .remove_player_item
        .on_pre(PRIORITY_DEFAULT, |_, _, _| Status::Supercede(true));
    free_and_check(&mut w, item);
}
