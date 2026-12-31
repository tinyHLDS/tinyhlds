//! The weapon, grenade, bomb and bullet hooks. For each: a handler sees one call with the
//! arguments below, Supercede leaves the world as it was, and Override replaces a result. The
//! last tests go in through what a client does: the fire, reload and use buttons and a think.

use gs_hooks::surface::{EngineApi, GameDll, TraceResult};
use gs_hooks::{CombatHooks, Status, PRIORITY_DEFAULT};

use crate::actors::Actors;
use crate::combat::buckshot::{Cone, Volley};
use crate::combat::bullets::{self, Bullet, Shot};
use crate::combat::multidamage;
use crate::consts::{DMG_BLAST, DMG_BULLET, DMG_EXPLOSION, IN_ATTACK, IN_RELOAD, IN_USE};
use crate::entity::GameState;
use crate::item_hook_tests::{
    check_query, check_result, check_void, probe, status, world, Case, Log, Mode, World,
};
use crate::player::signals::SIGNAL_BOMB;
use crate::player::{Team, FL_ONGROUND};
use crate::weapons::{base, kick};
use crate::{bomb, grenade, tank};

const P: u16 = 1;
const ZERO: [f32; 3] = [0.0; 3];
const AHEAD: [f32; 3] = [1.0, 0.0, 0.0];

/// Runs `f` with the game's state, its actors and the engine.
fn with<R>(
    w: &mut World,
    f: impl FnOnce(&mut GameState, &mut Actors<'_>, &mut dyn EngineApi) -> R,
) -> R {
    let game = &mut w.game;
    let mut actors = Actors {
        players: &mut game.players,
        rules: &mut game.rules,
        ids: &game.ids,
        hooks: game.combat_hooks.get_mut().expect("the hooks"),
    };
    f(&mut game.state, &mut actors, &mut w.eng)
}

/// Gives `classname`, takes it in hand and lets the player and it act at once.
fn hold(w: &mut World, classname: &str) {
    w.item = w.give(classname);
    let _ = w.game.client_command(&mut w.eng, P, classname);
    ready(w);
}

fn ready(w: &mut World) {
    w.game.rules.freeze_period = false;
    w.game.players.get_mut(&P).expect("the player").can_shoot = true;
    let player = w.game.players.get_mut(&P).expect("the player");
    player.next_attack = 0.0;
    assert_eq!(player.active, Some(w.item), "in hand");
    let gun = w.game.state.weapons.get_mut(w.item).expect("the weapon");
    gun.next_primary_attack = -1.0;
    gun.next_secondary_attack = -1.0;
}

/// The reserve of `ammo` at `rounds` and an empty clip.
fn empty_clip(w: &mut World, ammo: &str, rounds: i32) {
    let index = w.game.state.registry.ammo_index(Some(ammo)) as usize;
    w.game.players.get_mut(&P).expect("the player").ammo[index] = rounds;
    w.game.state.weapons.get_mut(w.item).expect("the gun").clip = 0;
}

fn ak47(w: &mut World) {
    hold(w, "weapon_ak47");
}

fn empty_ak47(w: &mut World) {
    ak47(w);
    empty_clip(w, "762Nato", 90);
}

fn empty_m3(w: &mut World) {
    hold(w, "weapon_m3");
    empty_clip(w, "buckshot", 32);
}

/// A grenade of the kind, its entity in `item`.
fn live_grenade(w: &mut World, kind: &str) {
    let hooks = CombatHooks::default();
    let (state, eng) = (&mut w.game.state, &mut w.eng);
    w.item = match kind {
        "he" => grenade::shoot_timed2(state, eng, P, ZERO, ZERO, 1.5, 0, 2, &hooks),
        "flash" => grenade::shoot_timed(state, eng, P, ZERO, ZERO, 1.5, &hooks),
        _ => grenade::shoot_smoke(state, eng, P, ZERO, ZERO, 1.5, 0, &hooks),
    }
    .expect("a grenade");
}

fn planted(w: &mut World) {
    let hooks = CombatHooks::default();
    w.item = bomb::shoot_satchel_charge(
        &mut w.game.state,
        &mut w.eng,
        P,
        ZERO,
        ZERO,
        45,
        None,
        &hooks,
    )
    .expect("the bomb");
    if let Some(v) = w.eng.ent_mut(P) {
        v.flags |= FL_ONGROUND;
    }
}

fn floor() -> TraceResult {
    TraceResult {
        fraction: 0.5,
        end_pos: [0.0, 0.0, -8.0],
        plane_normal: [0.0, 0.0, 1.0],
        ..TraceResult::default()
    }
}

/// The floor's plain values, as the explosion probes format them after the grenade.
fn blast(w: &World, bits: i32) -> String {
    let tr = floor();
    format!(
        "{:?}",
        (w.item, tr.fraction, tr.end_pos, tr.plane_normal, bits)
    )
}

#[test]
fn deploy_reload_and_frame() {
    check_query(
        Case {
            setup: ak47,
            register: probe!(can_deploy, false, false, |a| a.item),
            run: |w| {
                let game = &mut w.game;
                let hooks = game.combat_hooks.get_mut().expect("the hooks");
                let player = game.players.get(&P).expect("the player");
                base::can_deploy(&game.state, &mut w.eng, player, w.item, hooks)
            },
            args: |w| w.item.to_string(),
        },
        true,
        false,
        false,
    );
    check_result(
        Case {
            setup: ak47,
            register: probe!(default_deploy, false, false, |a| (
                a.item,
                a.view_model,
                a.weapon_model,
                a.anim,
                a.anim_ext,
                a.skiplocal
            )),
            run: |w| {
                let game = &mut w.game;
                let hooks = game.combat_hooks.get_mut().expect("the hooks");
                let player = game.players.get_mut(&P).expect("the player");
                let deploy = base::Deployment {
                    view: "models/v_x.mdl",
                    world: "models/p_x.mdl",
                    anim: 3,
                    ext: "rifle",
                    skiplocal: false,
                };
                base::default_deploy(
                    &mut game.state,
                    &mut w.eng,
                    P,
                    player,
                    w.item,
                    &deploy,
                    hooks,
                )
            },
            args: |w| {
                format!(
                    "({}, \"models/v_x.mdl\", \"models/p_x.mdl\", 3, \"rifle\", false)",
                    w.item
                )
            },
        },
        false,
        false,
    );
    check_result(
        Case {
            setup: empty_ak47,
            register: probe!(default_reload, false, false, |a| (
                a.item,
                a.clip_size,
                a.anim,
                a.delay
            )),
            run: |w| {
                let item = w.item;
                with(w, |s, a, e| {
                    base::default_reload(s, a, e, P, item, 30, 1, 2.5)
                })
            },
            args: |w| format!("({}, 30, 1, 2.5)", w.item),
        },
        false,
        false,
    );
    check_result(
        Case {
            setup: empty_m3,
            register: probe!(default_shotgun_reload, false, false, |a| (
                a.item,
                a.anim,
                a.start_anim,
                a.delay,
                a.start_delay,
                a.sound1,
                a.sound2
            )),
            run: |w| {
                let item = w.item;
                with(w, |s, a, e| {
                    let sounds = ["a.wav", "b.wav"];
                    base::default_shotgun_reload(s, a, e, P, item, 3, 5, 0.45, 0.55, &sounds)
                })
            },
            args: |w| format!("({}, 3, 5, 0.45, 0.55, \"a.wav\", \"b.wav\")", w.item),
        },
        false,
        false,
    );
    check_void(Case {
        setup: |w| {
            empty_ak47(w);
            w.game
                .state
                .weapons
                .get_mut(w.item)
                .expect("the gun")
                .in_reload = true;
        },
        register: probe!(item_post_frame, (), (), |a| a.item),
        run: |w| {
            let item = w.item;
            with(w, |s, a, e| base::item_post_frame(s, a, e, P, item))
        },
        args: |w| w.item.to_string(),
    });
}

#[test]
fn kick_and_animation() {
    check_void(Case {
        setup: ak47,
        register: probe!(kick_back, (), (), |a| (
            a.item,
            a.up_base,
            a.lateral_base,
            a.up_modifier,
            a.lateral_modifier,
            a.up_max,
            a.lateral_max,
            a.direction_change
        )),
        run: |w| {
            let k = kick::Kick {
                up_base: 1.0,
                lateral_base: 0.5,
                up_modifier: 0.25,
                lateral_modifier: 0.125,
                up_max: 5.0,
                lateral_max: 4.0,
                direction_change: 7,
            };
            let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
            kick::kick_back(&mut w.game.state, &mut w.eng, w.item, &k, hooks);
        },
        args: |w| format!("({}, 1.0, 0.5, 0.25, 0.125, 5.0, 4.0, 7)", w.item),
    });
    check_void(Case {
        setup: ak47,
        register: probe!(send_weapon_anim, (), (), |a| (a.item, a.anim, a.skiplocal)),
        run: |w| {
            let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
            base::send_weapon_anim(&mut w.eng, P, w.item, 4, false, hooks);
        },
        args: |w| format!("({}, 4, false)", w.item),
    });
}

/// The result of a hook that makes an entity: whether it is the overriding handler's.
fn made(entity: Option<u16>) -> Option<u16> {
    entity.map(|e| if e == 60 { 60 } else { 0 })
}

#[test]
fn throws_and_plant() {
    check_result(
        Case {
            setup: |w| hold(w, "weapon_hegrenade"),
            register: probe!(throw_grenade, None, Some(60), |a| (
                a.player, a.item, a.src, a.velocity, a.time, a.usevent
            )),
            run: |w| {
                let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
                made(grenade::throw_grenade(
                    &mut w.game.state,
                    &mut w.eng,
                    hooks,
                    P,
                    w.item,
                    ZERO,
                    AHEAD,
                    1.5,
                    9,
                    2,
                ))
            },
            args: |w| format!("{:?}", (P, w.item, ZERO, AHEAD, 1.5_f32, 9)),
        },
        None,
        Some(60),
    );
    check_result(
        Case {
            setup: |_| {},
            register: probe!(throw_he_grenade, None, Some(60), |a| (
                a.owner, a.start, a.velocity, a.time, a.team, a.usevent
            )),
            run: |w| {
                let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
                let (s, e) = (&mut w.game.state, &mut w.eng);
                made(grenade::shoot_timed2(
                    s, e, P, ZERO, AHEAD, 1.5, 9, 2, hooks,
                ))
            },
            args: |_| format!("{:?}", (P, ZERO, AHEAD, 1.5_f32, 2, 9)),
        },
        None,
        Some(60),
    );
    check_result(
        Case {
            setup: |_| {},
            register: probe!(throw_flashbang, None, Some(60), |a| (
                a.owner, a.start, a.velocity, a.time
            )),
            run: |w| {
                let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
                let (s, e) = (&mut w.game.state, &mut w.eng);
                made(grenade::shoot_timed(s, e, P, ZERO, AHEAD, 1.5, hooks))
            },
            args: |_| format!("{:?}", (P, ZERO, AHEAD, 1.5_f32)),
        },
        None,
        Some(60),
    );
    check_result(
        Case {
            setup: |_| {},
            register: probe!(throw_smoke_grenade, None, Some(60), |a| (
                a.owner, a.start, a.velocity, a.time, a.usevent
            )),
            run: |w| {
                let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
                let (s, e) = (&mut w.game.state, &mut w.eng);
                made(grenade::shoot_smoke(s, e, P, ZERO, AHEAD, 1.5, 9, hooks))
            },
            args: |_| format!("{:?}", (P, ZERO, AHEAD, 1.5_f32, 9)),
        },
        None,
        Some(60),
    );
    check_result(
        Case {
            setup: |_| {},
            register: probe!(plant_bomb, None, Some(60), |a| (a.owner, a.start, a.angles)),
            run: |w| {
                let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
                let (s, e) = (&mut w.game.state, &mut w.eng);
                made(bomb::shoot_satchel_charge(
                    s, e, P, ZERO, AHEAD, 45, None, hooks,
                ))
            },
            args: |_| format!("{:?}", (P, ZERO, AHEAD)),
        },
        None,
        Some(60),
    );
}

#[test]
fn explosions() {
    check_void(Case {
        setup: |w| live_grenade(w, "he"),
        register: probe!(explode_he_grenade, (), (), |a| (
            a.grenade,
            a.fraction,
            a.end_pos,
            a.plane_normal,
            a.bits
        )),
        run: |w| {
            let item = w.item;
            with(w, |s, a, e| {
                grenade::explode3(s, a, e, item, &floor(), DMG_EXPLOSION);
            });
        },
        args: |w| blast(w, DMG_EXPLOSION),
    });
    check_void(Case {
        setup: |w| live_grenade(w, "flash"),
        register: probe!(explode_flashbang, (), (), |a| (
            a.grenade,
            a.fraction,
            a.end_pos,
            a.plane_normal,
            a.bits
        )),
        run: |w| {
            let item = w.item;
            with(w, |s, a, e| grenade::explode_flash(s, a, e, item, &floor()));
        },
        args: |w| blast(w, DMG_BLAST),
    });
    check_void(Case {
        setup: |w| live_grenade(w, "smoke"),
        register: probe!(explode_smoke_grenade, (), (), |a| a.grenade),
        run: |w| {
            let item = w.item;
            with(w, |s, a, e| grenade::sg_detonate(s, a, e, item));
        },
        args: |w| w.item.to_string(),
    });
}

#[test]
fn bomb_defuse_and_use_empty() {
    check_void(Case {
        setup: planted,
        register: probe!(defuse_bomb_start, (), (), |a| (a.bomb, a.player)),
        run: |w| {
            let item = w.item;
            with(w, |s, a, e| bomb::defuse_start(s, a, e, item, P));
        },
        args: |w| format!("({}, 1)", w.item),
    });
    check_void(Case {
        setup: planted,
        register: probe!(defuse_bomb_end, (), (), |a| (a.bomb, a.player, a.defused)),
        run: |w| {
            let item = w.item;
            with(w, |s, a, e| bomb::defuse_end(s, a, e, item, P, true));
        },
        args: |w| format!("({}, 1, true)", w.item),
    });
    check_void(Case {
        setup: |_| {},
        register: probe!(use_empty, (), (), |a| a.player),
        run: |w| {
            let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
            crate::player::use_key::use_empty(&mut w.eng, P, hooks);
        },
        args: |_| "1".to_string(),
    });
}

#[test]
fn bullets_and_damage_queue() {
    check_query(
        Case {
            setup: |_| {},
            register: probe!(is_penetrable_entity, false, false, |a| (
                a.src, a.end, a.attacker, a.hit
            )),
            run: |w| {
                let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
                bullets::is_penetrable_entity(&mut w.eng, hooks, ZERO, AHEAD, P, 7)
            },
            args: |_| format!("{:?}", (ZERO, AHEAD, P, 7)),
        },
        true,
        false,
        false,
    );
    check_void(Case {
        setup: |_| {},
        register: probe!(fire_bullets, (), (), |a| (
            a.entity,
            a.shots,
            a.src,
            a.dir,
            a.spread,
            a.distance,
            a.bullet_type,
            a.tracer_freq,
            a.damage,
            a.attacker
        )),
        run: |w| {
            let aim = tank::Aim {
                src: ZERO,
                cone: Cone {
                    dir: AHEAD,
                    right: [0.0, -1.0, 0.0],
                    up: [0.0, 0.0, 1.0],
                    spread: [0.0, 0.0],
                },
            };
            with(w, |s, a, e| {
                tank::fire_bullets(s, a, e, P, &aim, Bullet::Monster9mm, 10, P);
            });
        },
        args: |_| format!("{:?}", (P, 1, ZERO, AHEAD, ZERO, 4096.0_f32, 6, 1, 10, P)),
    });
    check_void(Case {
        setup: |_| {},
        register: probe!(fire_buckshots, (), (), |a| (
            a.entity,
            a.shots,
            a.src,
            a.dir,
            a.spread,
            a.distance,
            a.tracer_freq,
            a.damage,
            a.attacker
        )),
        run: |w| {
            let volley = Volley {
                pellets: 9,
                src: ZERO,
                cone: Cone {
                    dir: AHEAD,
                    right: [0.0, -1.0, 0.0],
                    up: [0.0, 0.0, 1.0],
                    spread: [0.25, 0.5],
                },
                distance: 3000.0,
            };
            with(w, |s, a, e| {
                crate::combat::buckshot::fire_buckshots(s, a, e, P, &volley);
            });
        },
        args: |_| {
            let spread = [0.25_f32, 0.5, 0.0];
            format!("{:?}", (P, 9, ZERO, AHEAD, spread, 3000.0_f32, 0, 20, P))
        },
    });
    check_result(
        Case {
            setup: |_| {},
            register: probe!(fire_bullets3, ZERO, AHEAD, |a| (
                (a.entity, a.src, a.dir, a.spread, a.distance, a.penetration),
                (
                    a.bullet_type,
                    a.damage,
                    a.range_modifier,
                    a.attacker,
                    a.pistol,
                    a.shared_rand
                )
            )),
            run: |w| {
                let shot = Shot {
                    src: ZERO,
                    dir: AHEAD,
                    spread: 0.0,
                    distance: 8192.0,
                    penetration: 2,
                    bullet: Bullet::Player762mm,
                    damage: 36,
                    range_modifier: 0.98,
                    pistol: false,
                    seed: 5,
                    right: [0.0, -1.0, 0.0],
                    up: [0.0, 0.0, 1.0],
                };
                with(w, |s, a, e| bullets::fire_bullets3(s, a, e, P, P, &shot))
            },
            args: |_| {
                format!(
                    "{:?}",
                    (
                        (P, ZERO, AHEAD, 0.0_f32, 8192.0_f32, 2),
                        (11, 36, 0.98_f32, P, false, 5)
                    )
                )
            },
        },
        ZERO,
        AHEAD,
    );
    check_void(Case {
        setup: |w| {
            with(w, |s, a, e| {
                multidamage::add(s, a, e, P, 7, 10.0, DMG_BULLET)
            });
        },
        register: probe!(clear_multi_damage, (), (), |_a| ()),
        run: |w| {
            let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
            multidamage::clear(&mut w.game.state, &mut w.eng, hooks);
        },
        args: |_| "()".to_string(),
    });
    check_void(Case {
        setup: |_| {},
        register: probe!(add_multi_damage, (), (), |a| (
            a.inflictor,
            a.entity,
            a.damage,
            a.bits
        )),
        run: |w| {
            with(w, |s, a, e| {
                multidamage::add(s, a, e, P, 7, 10.0, DMG_BULLET)
            })
        },
        args: |_| format!("{:?}", (P, 7, 10.0_f32, DMG_BULLET)),
    });
    check_void(Case {
        setup: |w| {
            if let Some(v) = w.eng.ent_mut(P) {
                v.takedamage = 2;
            }
            with(w, |s, a, e| {
                multidamage::add(s, a, e, P, P, 10.0, DMG_BULLET);
            });
        },
        register: probe!(apply_multi_damage, (), (), |a| (a.inflictor, a.attacker)),
        run: |w| with(w, |s, a, e| multidamage::apply(s, a, e, P, P)),
        args: |_| "(1, 1)".to_string(),
    });
}

/// Logs the name of each of these hooks when it is called.
macro_rules! watch {
    ($w:ident, $log:ident, $($hook:ident),+) => {
        let hooks = $w.game.combat_hooks_mut();
        $(
            let log = $log.clone();
            hooks.$hook.on_pre(PRIORITY_DEFAULT, move |_, _, _| {
                log.lock().expect("the log").push(stringify!($hook).to_string());
                Status::Ignored
            });
        )+
    };
}

/// One frame of the player with `buttons` held.
fn frame(w: &mut World, buttons: i32) {
    if let Some(v) = w.eng.ent_mut(P) {
        v.button = buttons;
    }
    w.eng.frametime = 0.1;
    w.game.player_pre_think(&mut w.eng, P);
    w.game.player_post_think(&mut w.eng, P);
}

/// The names logged since the last take, sorted and without repeats.
fn take(log: &Log) -> Vec<String> {
    let mut names = std::mem::take(&mut *log.lock().expect("the log"));
    names.sort();
    names.dedup();
    names
}

#[track_caller]
fn has(names: &[String], want: &[&str]) {
    for name in want {
        assert!(names.iter().any(|n| n == name), "{name} in {names:?}");
    }
}

#[test]
fn a_rifle_fires_and_reloads() {
    let mut w = world();
    let log = Log::default();
    watch!(
        w,
        log,
        item_post_frame,
        fire_bullets3,
        kick_back,
        clear_multi_damage,
        default_reload
    );
    ak47(&mut w);
    take(&log);
    frame(&mut w, IN_ATTACK);
    has(
        &take(&log),
        &[
            "item_post_frame",
            "fire_bullets3",
            "kick_back",
            "clear_multi_damage",
        ],
    );
    ready(&mut w);
    frame(&mut w, IN_RELOAD);
    has(&take(&log), &["default_reload"]);
}

#[test]
fn a_shotgun_fires_and_reloads() {
    let mut w = world();
    let log = Log::default();
    watch!(
        w,
        log,
        fire_buckshots,
        default_shotgun_reload,
        send_weapon_anim
    );
    hold(&mut w, "weapon_m3");
    take(&log);
    frame(&mut w, IN_ATTACK);
    has(&take(&log), &["fire_buckshots"]);
    empty_clip(&mut w, "buckshot", 32);
    ready(&mut w);
    frame(&mut w, IN_RELOAD);
    has(&take(&log), &["default_shotgun_reload", "send_weapon_anim"]);
}

#[test]
fn a_thrown_flashbang_explodes() {
    let mut w = world();
    let log = Log::default();
    watch!(w, log, throw_grenade, throw_flashbang, explode_flashbang);
    hold(&mut w, "weapon_flashbang");
    frame(&mut w, IN_ATTACK);
    let gun = w.game.state.weapons.get_mut(w.item).expect("the grenade");
    gun.time_weapon_idle = -1.0;
    frame(&mut w, 0);
    has(&take(&log), &["throw_grenade", "throw_flashbang"]);
    let thrown = *w
        .game
        .state
        .grenades
        .keys()
        .next()
        .expect("a grenade in the air");
    for step in 1..40 {
        w.eng.set_time(2.0 + 0.1 * step as f32);
        w.game.think(&mut w.eng, thrown);
    }
    has(&take(&log), &["explode_flashbang"]);
}

#[test]
fn a_bomb_is_planted_and_defused() {
    let mut w = world();
    let log = Log::default();
    watch!(w, log, plant_bomb, defuse_bomb_start, defuse_bomb_end);
    w.game.players.get_mut(&P).expect("the player").team = Some(Team::Terrorist);
    hold(&mut w, "weapon_c4");
    let mut now = 2.0;
    for _ in 0..50 {
        now += 0.1;
        w.eng.set_time(now);
        if let Some(v) = w.eng.ent_mut(P) {
            v.flags |= FL_ONGROUND;
        }
        let player = w.game.players.get_mut(&P).expect("the player");
        player.signals.signal(SIGNAL_BOMB);
        player.signals.update();
        frame(&mut w, IN_ATTACK);
    }
    has(&take(&log), &["plant_bomb"]);
    let planted = *w
        .game
        .state
        .grenades
        .keys()
        .next()
        .expect("the planted bomb");
    w.game.players.get_mut(&P).expect("the player").team = Some(Team::CounterTerrorist);
    // The bomb in front of the eyes. The double links no boxes of its own.
    let origin = w.eng.ent(P).expect("the player").origin;
    let at = [origin[0] + 32.0, origin[1], origin[2]];
    if let Some(v) = w.eng.ent_mut(planted) {
        v.origin = at;
        v.absmin = at.map(|c| c - 8.0);
        v.absmax = at.map(|c| c + 8.0);
    }
    if let Some(v) = w.eng.ent_mut(P) {
        v.v_angle = [0.0; 3];
    }
    for _ in 0..150 {
        now += 0.1;
        w.eng.set_time(now);
        if let Some(v) = w.eng.ent_mut(P) {
            v.flags |= FL_ONGROUND;
        }
        frame(&mut w, IN_USE);
        w.game.think(&mut w.eng, planted);
    }
    has(&take(&log), &["defuse_bomb_start", "defuse_bomb_end"]);
}
