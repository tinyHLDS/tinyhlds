//! The item and weapon hooks scripts hook by class: each fires once for the act, with the
//! item as its subject, and Supercede leaves the act undone.

use gs_hooks::surface::{CvarRef, EngineApi, GameDll};
use gs_hooks::{Status, PRIORITY_DEFAULT};

use crate::consts::{IN_ATTACK, IN_ATTACK2, IN_RELOAD};
use crate::item_hook_tests::{world, Log, World};

const P: u16 = 1;

/// A handler on `$hook` that logs its subject and blocks when `$block` says so.
macro_rules! hook {
    ($w:ident, $log:ident, $block:expr, $hook:ident, |$a:ident| $subject:expr, $result:expr) => {{
        let log = $log.clone();
        let block: bool = $block;
        $w.game
            .combat_hooks_mut()
            .$hook
            .on_pre(PRIORITY_DEFAULT, move |_, _, $a| {
                log.lock().expect("the log").push(format!("{}", $subject));
                if block {
                    Status::Supercede($result)
                } else {
                    Status::Ignored
                }
            });
    }};
}

fn hold(w: &mut World, classname: &str) {
    w.item = w.give(classname);
    let _ = w.game.client_command(&mut w.eng, P, classname);
    ready(w);
}

fn ready(w: &mut World) {
    w.game.rules.freeze_period = false;
    let player = w.game.players.get_mut(&P).expect("the player");
    player.can_shoot = true;
    player.next_attack = 0.0;
    let gun = w.game.state.weapons.get_mut(w.item).expect("the weapon");
    gun.next_primary_attack = -1.0;
    gun.next_secondary_attack = -1.0;
    gun.time_weapon_idle = -1.0;
}

fn frame(w: &mut World, buttons: i32) {
    if let Some(v) = w.eng.ent_mut(P) {
        v.button = buttons;
    }
    w.eng.frametime = 0.1;
    w.game.player_pre_think(&mut w.eng, P);
    w.game.player_post_think(&mut w.eng, P);
}

fn times(log: &Log, subject: u16) -> usize {
    let lines = std::mem::take(&mut *log.lock().expect("the log"));
    lines.iter().filter(|l| **l == subject.to_string()).count()
}

fn clip(w: &World) -> i32 {
    w.game.state.weapons.get(w.item).expect("the weapon").clip
}

#[test]
fn k1_primary_secondary_reload_and_idle_are_events_of_the_weapon() {
    for block in [false, true] {
        let mut w = world();
        let log = Log::default();
        hook!(w, log, block, weapon_primary_attack, |a| a.item, ());
        hold(&mut w, "weapon_ak47");
        frame(&mut w, IN_ATTACK);
        assert_eq!(times(&log, w.item), 1);
        assert_eq!(clip(&w), if block { 30 } else { 29 });

        let mut w = world();
        let log = Log::default();
        hook!(w, log, block, weapon_secondary_attack, |a| a.item, ());
        hold(&mut w, "weapon_awp");
        times(&log, w.item);
        frame(&mut w, IN_ATTACK2);
        assert_eq!(times(&log, w.item), 1);
        let fov = w.game.players[&P].hud.fov;
        assert_eq!(fov == 90, block, "{fov}");

        let mut w = world();
        let log = Log::default();
        hook!(w, log, block, weapon_reload, |a| a.item, ());
        hold(&mut w, "weapon_ak47");
        let ammo = w.game.state.registry.ammo_index(Some("762Nato")) as usize;
        w.game.players.get_mut(&P).expect("the player").ammo[ammo] = 90;
        w.game.state.weapons.get_mut(w.item).expect("the gun").clip = 1;
        frame(&mut w, IN_RELOAD);
        assert_eq!(times(&log, w.item), 1);
        let reloading = w.game.state.weapons.get(w.item).expect("the gun").in_reload;
        assert_eq!(reloading, !block);

        let mut w = world();
        let log = Log::default();
        hook!(w, log, block, weapon_idle, |a| a.item, ());
        hold(&mut w, "weapon_ak47");
        w.game
            .state
            .weapons
            .get_mut(w.item)
            .expect("the gun")
            .play_empty_sound = false;
        times(&log, w.item);
        frame(&mut w, 0);
        assert_eq!(times(&log, w.item), 1);
        let ready = w
            .game
            .state
            .weapons
            .get(w.item)
            .expect("the gun")
            .play_empty_sound;
        assert_eq!(ready, !block);
    }
}

#[test]
fn k1_an_item_is_added_deployed_holstered_and_dropped() {
    let mut w = world();
    let log = Log::default();
    hook!(w, log, false, item_add_to_player, |a| a.item, true);
    hook!(w, log, false, item_attach_to_player, |a| a.item, ());
    hook!(w, log, false, weapon_extract_ammo, |a| a.item, true);
    let item = w.give("weapon_ak47");
    assert_eq!(times(&log, item), 3);

    hook!(w, log, false, item_deploy, |a| a.item, true);
    hold(&mut w, "weapon_ak47");
    let _ = times(&log, 0);

    let mut w = world();
    let log = Log::default();
    hook!(w, log, true, item_add_to_player, |a| a.item, false);
    hook!(w, log, false, item_attach_to_player, |a| a.item, ());
    let held = w.game.players[&P].items;
    let _ = crate::weapons::inventory::give_named_item(
        &mut w.game.state,
        &mut w.eng,
        &w.game.ids,
        &w.game.rules,
        &mut w.game.players,
        P,
        "weapon_ak47",
        w.game.combat_hooks.get_mut().expect("the hooks"),
    );
    assert_eq!(w.game.players[&P].items, held, "refused");
    assert_eq!(std::mem::take(&mut *log.lock().expect("the log")).len(), 1);

    for block in [false, true] {
        let mut w = world();
        let log = Log::default();
        hook!(w, log, block, item_deploy, |a| a.item, false);
        w.give("weapon_ak47");
        let second = w.give("weapon_deagle");
        times(&log, 0);
        let _ = w.game.client_command(&mut w.eng, P, "weapon_deagle");
        assert_eq!(times(&log, second), 1);
        let view = w.eng.ent_mut(P).expect("the player").viewmodel.clone();
        assert_eq!(view.contains("deagle"), !block, "{view}");

        let mut w = world();
        let log = Log::default();
        hook!(w, log, block, item_holster, |a| a.item, ());
        hold(&mut w, "weapon_ak47");
        let second = w.give("weapon_deagle");
        times(&log, 0);
        let _ = w.game.client_command(&mut w.eng, P, "weapon_deagle");
        assert_eq!(times(&log, w.item), 1);
        assert_eq!(w.game.players[&P].active, Some(second));

        let mut w = world();
        let log = Log::default();
        hook!(w, log, block, item_drop, |a| a.item, ());
        hold(&mut w, "weapon_ak47");
        let _ = w.game.client_command(&mut w.eng, P, "drop");
        assert_eq!(times(&log, w.item), 0, "a dropped gun goes into a box");
        // The box kills what it holds when its time is up: that is the item's Drop.
        if let Some(bx) = w.boxed() {
            w.game.think(&mut w.eng, bx);
        }
        assert_eq!(times(&log, w.item), 1);
    }
}

#[test]
fn k1_dry_fire_and_a_second_copy_are_events_of_the_weapon() {
    for block in [false, true] {
        let mut w = world();
        let log = Log::default();
        hook!(w, log, block, weapon_play_empty_sound, |a| a.item, ());
        hold(&mut w, "weapon_ak47");
        w.game.state.weapons.get_mut(w.item).expect("the gun").clip = 0;
        w.game
            .state
            .weapons
            .get_mut(w.item)
            .expect("the gun")
            .play_empty_sound = true;
        w.eng.sounds.clear();
        frame(&mut w, IN_ATTACK);
        assert_eq!(times(&log, w.item), 1);
        let click = format!("{:?}", w.eng.sounds).contains("dryfire");
        assert_eq!(click, !block);

        let mut w = world();
        let log = Log::default();
        hook!(w, log, block, weapon_reset_empty_sound, |a| a.item, ());
        hold(&mut w, "weapon_ak47");
        w.game
            .state
            .weapons
            .get_mut(w.item)
            .expect("the gun")
            .play_empty_sound = false;
        times(&log, 0);
        frame(&mut w, 0);
        assert_eq!(times(&log, w.item), 1);

        let mut w = world();
        let log = Log::default();
        hook!(w, log, block, item_add_duplicate, |a| a.item, false);
        let held = w.give("weapon_ak47");
        let index = w.game.state.registry.ammo_index(Some("762Nato")) as usize;
        let before = w.game.players[&P].ammo[index];
        times(&log, 0);
        let _ = crate::weapons::inventory::give_named_item(
            &mut w.game.state,
            &mut w.eng,
            &w.game.ids,
            &w.game.rules,
            &mut w.game.players,
            P,
            "weapon_ak47",
            w.game.combat_hooks.get_mut().expect("the hooks"),
        );
        assert_eq!(times(&log, held), 1);
        assert_eq!(w.game.players[&P].ammo[index] == before, block);
    }
}

#[test]
fn k1_the_questions_an_item_is_asked() {
    for block in [false, true] {
        let mut w = world();
        let log = Log::default();
        hold(&mut w, "weapon_ak47");
        hook!(w, log, block, item_can_holster, |a| a.item, false);
        let second = w.give("weapon_deagle");
        times(&log, 0);
        let _ = w.game.client_command(&mut w.eng, P, "weapon_deagle");
        assert_eq!(times(&log, w.item), 1);
        let active = w.game.players[&P].active;
        assert_eq!(active == Some(second), !block);

        let mut w = world();
        let log = Log::default();
        hook!(w, log, block, item_max_speed, |a| a.item, 100.0);
        hold(&mut w, "weapon_ak47");
        let speed = w.game.players[&P].active_max_speed;
        assert_eq!(speed, Some(if block { 100.0 } else { 221.0 }));

        let mut w = world();
        let log = Log::default();
        hook!(w, log, block, item_can_drop, |a| a.item, false);
        hold(&mut w, "weapon_ak47");
        let _ = w.game.client_command(&mut w.eng, P, "drop");
        assert_eq!(times(&log, w.item), 1);
        let held = w.game.players[&P].items[1];
        assert_eq!(held == Some(w.item), block);

        let mut w = world();
        let log = Log::default();
        hook!(w, log, block, item_pre_frame, |a| a.item, ());
        hold(&mut w, "weapon_ak47");
        times(&log, 0);
        frame(&mut w, 0);
        assert_eq!(times(&log, w.item), 1);

        let mut w = world();
        let log = Log::default();
        hook!(w, log, block, weapon_retire, |a| a.item, ());
        hold(&mut w, "weapon_hegrenade");
        crate::weapons::base::retire_weapon(
            &mut w.game.state,
            &mut w.eng,
            &w.game.rules,
            P,
            w.game.players.get_mut(&P).expect("the player"),
            w.item,
            w.game.combat_hooks.get_mut().expect("the hooks"),
        );
        assert_eq!(times(&log, w.item), 1);
    }
}

/// Sets `$hook` to answer `$answer` and to log its subject.
macro_rules! answer {
    ($w:ident, $log:ident, $hook:ident, |$a:ident| $subject:expr, $answer:expr) => {{
        let log = $log.clone();
        $w.game
            .combat_hooks_mut()
            .$hook
            .on_pre(PRIORITY_DEFAULT, move |_, _, $a| {
                log.lock().expect("the log").push(format!("{}", $subject));
                Status::Supercede($answer)
            });
    }};
}

/// The parts of the game that a step of another module takes.
macro_rules! parts {
    ($w:ident) => {
        crate::actors::Actors {
            players: &mut $w.game.players,
            rules: &mut $w.game.rules,
            ids: &$w.game.ids,
            hooks: $w.game.combat_hooks.get_mut().expect("the hooks"),
        }
    };
}

fn entity(w: &mut World, classname: &str) -> u16 {
    let e = w.eng.create_entity().expect("an edict");
    let v = w.eng.ent_mut(e).expect("the entity");
    v.classname = classname.to_string();
    e
}

#[test]
fn k1_extract_clip_ammo_is_an_event_and_its_answer_is_used() {
    for block in [false, true] {
        let mut w = world();
        let log = Log::default();
        hook!(w, log, block, weapon_extract_clip_ammo, |a| a.item, 7);
        let item = w.give("weapon_ak47");
        let mut player = w.game.players.remove(&P).expect("the player");
        let got = crate::weapons::ammo::extract_clip_ammo(
            &mut w.game.state,
            &mut w.eng,
            &w.game.ids,
            P,
            &mut player,
            item,
            w.game.combat_hooks.get_mut().expect("the hooks"),
        );
        assert_eq!(times(&log, item), 1);
        assert_eq!(got == 7, block, "{got}");
    }
}

#[test]
fn k1_blood_color_and_trace_bleed_decide_the_blood_of_a_hit() {
    use crate::combat::trace_attack::{trace_attack, Hit};
    use gs_hooks::surface::TraceResult;
    // The colour a handler answers, or none for the game's own; then whether a breakable,
    // which has no blood of its own, shows some.
    for (answer, bleeds) in [(None, false), (Some(247), true), (Some(-1), false)] {
        let mut w = world();
        let log = Log::default();
        if let Some(color) = answer {
            answer!(w, log, blood_color, |a| a.ent, color);
        }
        answer!(w, log, trace_bleed, |a| a.bits, ());
        let e = entity(&mut w, "info_target");
        {
            w.eng.ent_mut(e).expect("it").takedamage = crate::consts::DAMAGE_YES;
        }
        let tr = TraceResult {
            hit: e,
            fraction: 0.5,
            ..Default::default()
        };
        let hit = Hit {
            attacker: P,
            damage: 30.0,
            dir: [1.0, 0.0, 0.0],
            tr: &tr,
            bits: 2,
        };
        for cvar in ["violence_hblood", "violence_ablood"] {
            w.eng.cvar_register(cvar, "1", 0);
        }
        w.eng.sent.clear();
        let mut actors = parts!(w);
        trace_attack(&mut w.game.state, &mut actors, &mut w.eng, e, &hit);
        assert_eq!(!w.eng.sent.is_empty(), bleeds, "{answer:?}");
        let lines = log.lock().expect("the log").join(" ");
        assert_eq!(lines.ends_with(" 2"), bleeds, "{lines}");
    }
}

#[test]
fn k1_object_caps_decides_what_a_round_restart_removes() {
    let mut w = world();
    let e = entity(&mut w, "info_target");
    w.game.state.set_kind(e, crate::kind::Kind::FuncWater);
    let log = Log::default();
    // FCAP_MUST_RELEASE.
    let log2 = log.clone();
    w.game
        .combat_hooks_mut()
        .object_caps
        .on_pre(PRIORITY_DEFAULT, move |_, _, a| {
            log2.lock().expect("the log").push(format!("{}", a.ent));
            if a.ent == e {
                Status::Supercede(0x200)
            } else {
                Status::Ignored
            }
        });
    let mut actors = parts!(w);
    crate::multiplay::cleanup::reset_entities(&mut w.game.state, &mut actors, &mut w.eng);
    assert_eq!(times(&log, e), 1);
    assert!(w
        .eng
        .ent(e)
        .is_none_or(|v| v.flags & crate::consts::FL_KILLME != 0));
}

#[test]
fn k1_next_target_delay_and_in_world_answer_for_the_game() {
    let mut w = world();
    let log = Log::default();
    let (a, b) = (entity(&mut w, "path_corner"), entity(&mut w, "path_corner"));
    answer!(w, log, next_target, |a| a.ent, b);
    answer!(w, log, toggle_delay, |a| a.ent, 2.5);
    answer!(w, log, is_in_world, |a| a.ent, false);
    let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
    let next = crate::functrain::get_next_target(hooks, &mut w.eng, a);
    assert_eq!(next, Some(b));
    let delay = crate::functrain::get_delay(hooks, &w.game.state, &mut w.eng, a);
    assert_eq!(delay, 2.5);
    assert!(!crate::gib::in_world(hooks, &mut w.eng, a, 2000.0));
    assert_eq!(times(&log, a), 3);
}

#[test]
fn k1_an_item_update_and_a_map_restart_can_be_stopped() {
    let mut w = world();
    let log = Log::default();
    answer!(w, log, item_update_client_data, |a| a.item, ());
    w.ak47(30);
    let mut player = w.game.players.remove(&P).expect("the player");
    player.fweapon = false;
    w.eng.sent.clear();
    crate::weapons::base::update_client_data(
        w.game.combat_hooks.get_mut().expect("the hooks"),
        &mut w.eng,
        &w.game.ids,
        P,
        &mut player,
        &mut w.game.state.weapons,
        w.item,
    );
    assert_eq!(times(&log, w.item), 1);
    assert!(w.eng.sent.is_empty());
    w.game.players.insert(P, player);

    let wall = entity(&mut w, "func_wall_toggle");
    answer!(w, log, entity_restart, |a| a.ent, ());
    let before = format!("{:?}", gs_hooks::surface::EngineApi::ent(&w.eng, wall));
    let mut actors = parts!(w);
    crate::multiplay::cleanup::restart_other(
        &mut w.game.state,
        &mut actors,
        &mut w.eng,
        "func_wall_toggle",
    );
    assert_eq!(times(&log, wall), 1);
    let after = format!("{:?}", gs_hooks::surface::EngineApi::ent(&w.eng, wall));
    assert_eq!(before, after);
}

#[test]
fn k1_the_respawn_of_a_taken_item_and_of_ammo_is_an_event() {
    for (classname, block) in [
        ("item_battery", false),
        ("item_battery", true),
        ("ammo_762nato", false),
        ("ammo_762nato", true),
    ] {
        let mut w = world();
        let log = Log::default();
        hook!(w, log, block, item_respawn, |a| a.item, ());
        w.ak47(0);
        // A floor for DropToFloor, under the item.
        w.eng
            .walls
            .push(([1800.0, -200.0, -10.0], [2200.0, 200.0, 0.0]));
        let e = entity(&mut w, classname);
        w.eng.ent_mut(e).expect("it").origin = [2000.0, 0.0, 64.0];
        let keys = vec![("classname".to_string(), classname.to_string())];
        assert!(crate::factory::spawn(
            w.game.combat_hooks.get_mut().expect("the hooks"),
            &mut w.game.state,
            &mut w.eng,
            e,
            &keys
        ));
        w.eng.now += 2.0;
        w.game.think(&mut w.eng, e);
        w.game.touch(&mut w.eng, e, P);
        assert_eq!(times(&log, e), 1, "{classname}");
        let hidden = w.eng.ent(e).expect("it").effects & crate::consts::EF_NODRAW != 0;
        assert_eq!(hidden, !block, "{classname}");
    }
}

#[test]
fn k1_the_ammo_indexes_of_an_item_are_the_ones_the_game_uses() {
    for block in [false, true] {
        let mut w = world();
        let log = Log::default();
        if block {
            answer!(w, log, primary_ammo_index, |a| a.item, -1);
        }
        hold(&mut w, "weapon_ak47");
        let before = w.game.players[&P].account;
        assert!(w.game.client_command(&mut w.eng, P, "primammo"));
        assert_eq!(w.game.players[&P].account == before, block);

        // The slot named as the second ammo is emptied when the gun is packed.
        let mut w = world();
        let log = Log::default();
        let nine = w.game.state.registry.ammo_index(Some("9mm"));
        if block {
            answer!(w, log, secondary_ammo_index, |a| a.item, nine);
        }
        w.eng.cvar_set_string(CvarRef::Name("mp_ammodrop"), "2");
        w.game.players.get_mut(&P).expect("the player").ammo[nine as usize] = 24;
        hold(&mut w, "weapon_ak47");
        assert!(w.game.client_command(&mut w.eng, P, "drop weapon_ak47"));
        let left = w.game.players[&P].ammo[nine as usize];
        assert_eq!(left, if block { 0 } else { 24 });
    }
}

#[test]
fn k1_item_slot_and_add_weapon_decide_where_a_weapon_goes() {
    let mut w = world();
    let log = Log::default();
    answer!(w, log, item_slot, |a| a.item, 2);
    let item = w.give("weapon_ak47");
    assert_eq!(w.game.players[&P].items[2], Some(item));

    let mut w = world();
    let log = Log::default();
    answer!(w, log, add_weapon, |a| a.item, false);
    let game = &mut w.game;
    let _ = crate::weapons::inventory::give_named_item(
        &mut game.state,
        &mut w.eng,
        &game.ids,
        &game.rules,
        &mut game.players,
        P,
        "weapon_ak47",
        game.combat_hooks.get_mut().expect("the hooks"),
    );
    assert!(!log.lock().expect("the log").is_empty());
    assert_eq!(w.game.players[&P].items[1], None);
}

#[test]
fn k1_is_usable_and_should_weapon_idle_steer_the_weapon_frame() {
    for yes in [false, true] {
        let mut w = world();
        let log = Log::default();
        answer!(w, log, is_useable, |a| a.item, yes);
        hold(&mut w, "weapon_ak47");
        w.game.state.weapons.get_mut(w.item).expect("it").clip = 0;
        let slot = w.game.state.registry.ammo_index(Some("762Nato")) as usize;
        w.game.players.get_mut(&P).expect("the player").ammo[slot] = 30;
        frame(&mut w, 0);
        let gun = w.game.state.weapons.get(w.item).expect("it");
        assert_eq!(gun.in_reload, yes);

        let mut w = world();
        let log = Log::default();
        let idles = Log::default();
        answer!(w, log, should_weapon_idle, |a| a.item, yes);
        hook!(w, idles, false, weapon_idle, |a| a.item, ());
        hold(&mut w, "weapon_ak47");
        w.game
            .state
            .weapons
            .get_mut(w.item)
            .expect("it")
            .next_primary_attack = 5.0;
        frame(&mut w, IN_ATTACK);
        assert_eq!(times(&idles, w.item), usize::from(yes));
    }
}

#[test]
fn k1_a_thing_that_is_no_weapon_keeps_its_ammo_when_it_is_removed() {
    for no in [false, true] {
        let mut w = world();
        let log = Log::default();
        if no {
            answer!(w, log, is_weapon, |a| a.item, false);
        }
        w.give("weapon_hegrenade");
        let slot = w.game.state.registry.ammo_index(Some("HEGrenade")) as usize;
        let mut actors = parts!(w);
        crate::weapons::inventory::remove_player_item_ex(
            &mut w.game.state,
            &mut actors,
            &mut w.eng,
            P,
            "weapon_hegrenade",
            true,
        );
        let left = w.game.players[&P].ammo[slot];
        assert_eq!(left, i32::from(no));
    }
}

#[test]
fn k1_is_net_client_and_team_id_answer_the_callers() {
    for answer in [false, true] {
        let mut w = world();
        let log = Log::default();
        if answer {
            answer!(w, log, is_net_client, |a| a.ent, false);
            answer!(w, log, team_id, |a| a.ent, "CT".to_string());
        }
        let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
        w.eng.sent.clear();
        crate::effects::screen_fade_all(hooks, &w.game.state, &mut w.eng, [0; 10]);
        assert_eq!(w.eng.sent.is_empty(), answer);
        assert_eq!(
            crate::questions::team_id(hooks, &mut w.eng, P, 1),
            if answer { 2 } else { 1 }
        );
    }
}

#[test]
fn k1_should_fade_on_death_removes_a_gibbed_monster() {
    for answer in [false, true] {
        let mut w = world();
        let log = Log::default();
        if answer {
            answer!(w, log, should_fade_on_death, |a| a.ent, true);
        }
        let monster = entity(&mut w, "monster_generic");
        let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
        crate::gib::gib_monster(hooks, &mut w.game.state, &mut w.eng, monster);
        let flags = w.eng.ent(monster).map(|v| v.flags);
        assert_eq!(
            flags.is_some_and(|f| f & crate::consts::FL_KILLME != 0),
            answer
        );
    }
}

#[test]
fn k1_is_triggered_and_has_target_drive_a_multisource() {
    for answer in [false, true] {
        let mut w = world();
        let log = Log::default();
        if answer {
            answer!(w, log, is_triggered, |a| a.ent, false);
            answer!(w, log, has_target, |a| a.ent, false);
        }
        let source = entity(&mut w, "multisource");
        let row = crate::entity::MultiSource::default();
        w.game.state.multisources.insert(source, row);
        let mut actors = parts!(w);
        crate::trigger::multisource_use(&mut w.game.state, &mut actors, &mut w.eng, source, None);
        assert_eq!(times(&log, source), usize::from(answer));
    }
}

#[test]
fn k1_activate_and_the_collision_box_are_events_of_each_entity() {
    let mut w = world();
    let log = Log::default();
    hook!(w, log, true, set_object_collision_box, |a| a.ent, ());
    let item = entity(&mut w, "weapon_ak47");
    w.game
        .key_value(&mut w.eng, item, "classname", "weapon_ak47");
    w.game.spawn(&mut w.eng, item);
    assert_eq!(times(&log, item), 1);
    let activated = Log::default();
    hook!(w, activated, true, activate, |a| a.ent, ());
    w.game.server_activate(&mut w.eng, 32);
    assert_eq!(times(&activated, item), 1);
}

#[test]
fn k1_get_gun_position_is_asked_once_a_shot() {
    for gun in ["weapon_ak47", "weapon_usp"] {
        let mut w = world();
        let log = Log::default();
        hook!(w, log, false, gun_position, |a| a.ent, [0.0; 3]);
        hold(&mut w, gun);
        frame(&mut w, IN_ATTACK);
        assert_eq!(times(&log, P), 1, "{gun}");
    }
}

#[test]
fn k1_classify_decides_what_the_knife_hits() {
    for answer in [false, true] {
        let mut w = world();
        let log = Log::default();
        if answer {
            answer!(w, log, classify, |a| a.ent, 0);
        }
        let actors = parts!(w);
        let body = crate::weapons::knife::is_body(&w.game.state, &actors, &mut w.eng, P);
        assert_eq!(body, !answer);
    }
}

#[test]
fn k1_the_hot_questions_take_the_answer_of_a_script() {
    let mut w = world();
    let log = Log::default();
    answer!(w, log, is_alive, |a| a.ent, false);
    answer!(w, log, is_player, |a| a.ent, false);
    answer!(w, log, is_bot, |a| a.ent, true);
    answer!(w, log, center, |a| a.ent, [1.0, 2.0, 3.0]);
    answer!(w, log, eye_position, |a| a.ent, [f32::NAN; 3]);
    let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
    let eng = &mut w.eng;
    assert!(!crate::questions::is_alive(hooks, eng, P, true));
    assert!(crate::questions::is_bot(hooks, eng, P, false));
    assert_eq!(
        crate::questions::center(hooks, eng, P, [0.0; 3]),
        [1.0, 2.0, 3.0]
    );
    // A place that is not finite is refused.
    assert_eq!(
        crate::questions::eye_position(hooks, eng, P, [4.0; 3]),
        [4.0; 3]
    );
    let actors = parts!(w);
    assert!(!crate::combat::damage::is_player(&mut w.eng, &actors, P));
}

#[test]
fn k1_on_controls_decides_whether_a_train_is_driven() {
    for answer in [false, true] {
        let mut w = world();
        let log = Log::default();
        answer!(w, log, object_caps, |a| a.ent, i32::MAX);
        answer!(w, log, on_controls, |a| a.ent, answer);
        let train = entity(&mut w, "func_tracktrain");
        let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
        let can = crate::player::train::can_control(hooks, &w.game.state, &mut w.eng, train, P);
        assert_eq!(can, answer);
    }
}

#[test]
fn k1_the_attack_direction_is_from_the_centres_the_listeners_name() {
    let mut w = world();
    let log = Log::default();
    let other = entity(&mut w, "info_target");
    let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
    hooks.center.on_pre(PRIORITY_DEFAULT, move |_, _, a| {
        let mine = a.ent == other;
        log.lock().expect("the log").push(format!("{}", a.ent));
        Status::Supercede(if mine { [100.0, 0.0, 10.0] } else { [0.0; 3] })
    });
    let way = crate::combat::damage::attack_dir(hooks, &mut w.eng, P, other);
    assert_eq!(way, Some([1.0, 0.0, 0.0]));
}

#[test]
fn k1_hud_texts_go_to_those_the_listeners_call_net_clients() {
    for answer in [false, true] {
        let mut w = world();
        let log = Log::default();
        if answer {
            answer!(w, log, is_net_client, |a| a.ent, false);
        }
        let actors = parts!(w);
        let parms = crate::maprules::TextParms {
            x: -1.0,
            y: -1.0,
            effect: 0,
            color1: [0; 4],
            color2: [0; 4],
            fade_in: 0.0,
            fade_out: 0.0,
            hold: 1.0,
            fx: 0.0,
            channel: 1,
        };
        w.eng.sent.clear();
        crate::maprules::hud_message(actors.hooks, &mut w.eng, actors.players, P, &parms, "hi");
        assert_eq!(w.eng.sent.is_empty(), answer, "a HUD text");
        w.eng.ent_mut(P).expect("the player").flags |= crate::consts::FL_CLIENT;
        w.eng.sent.clear();
        crate::player::hint::show_message_args(
            actors.hooks,
            &mut w.eng,
            actors.ids,
            P,
            "#Hint_1",
            true,
        );
        assert_eq!(w.eng.sent.is_empty(), answer, "a hint");
    }
}

/// The message is tested before the activator is asked what it is.
#[test]
fn k1_a_trigger_with_no_message_does_not_ask_who_touched_it() {
    for message in [None, Some("hi")] {
        let mut w = world();
        let log = Log::default();
        answer!(w, log, is_player, |a| a.ent, true);
        let trigger = entity(&mut w, "trigger_multiple");
        w.game
            .key_value(&mut w.eng, trigger, "classname", "trigger_multiple");
        if let Some(text) = message {
            w.game.key_value(&mut w.eng, trigger, "message", text);
        }
        w.game.spawn(&mut w.eng, trigger);
        w.eng.ent_mut(P).expect("the player").flags |= crate::consts::FL_CLIENT;
        times(&log, P);
        w.game.touch(&mut w.eng, trigger, P);
        assert_eq!(
            times(&log, P),
            usize::from(message.is_some()),
            "{message:?}"
        );
    }
}

/// A dormant player is no valid one, and nobody asks more about it.
#[test]
fn k1_a_flash_does_not_ask_about_a_dormant_player() {
    for dormant in [false, true] {
        let mut w = world();
        let log = Log::default();
        answer!(w, log, is_net_client, |a| a.ent, true);
        if dormant {
            w.eng.ent_mut(P).expect("the player").flags |= crate::FL_DORMANT;
        }
        let mut actors = parts!(w);
        let bots = &mut w.game.state.bots;
        let time = (1.0, 1.0);
        crate::combat::flash::player_blind(
            bots,
            &mut actors,
            &mut w.eng,
            (P, None),
            time,
            1.0,
            1.0,
            255,
        );
        assert_eq!(times(&log, P), usize::from(!dormant), "{dormant}");
    }
}

/// The original asks the world too, and an entity that is said to be no brush gets no decal.
#[test]
fn k1_a_decal_asks_what_it_lands_on() {
    for answer in [false, true] {
        let mut w = world();
        let log = Log::default();
        if answer {
            answer!(w, log, bsp_model_question, |a| a.ent, false);
        }
        let tr = gs_hooks::surface::TraceResult {
            fraction: 0.5,
            ..Default::default()
        };
        w.game.state.decals.0.fill(1);
        w.eng.sent.clear();
        let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
        let decal = crate::decal::Decal::Gunshot1;
        crate::decal::decal_trace(hooks, &w.game.state, &mut w.eng, &tr, decal);
        assert_eq!(w.eng.sent.is_empty(), answer);
        assert_eq!(times(&log, 0), usize::from(answer));
    }
}

/// The original asks for the eyes once for each look of the status bar, and twice for each of the
/// 150 traces of impulse 204.
#[test]
fn k1_the_status_bar_and_impulse_204_ask_for_the_eyes() {
    let mut w = world();
    let log = Log::default();
    hook!(w, log, false, eye_position, |a| a.ent, [0.0; 3]);
    let actors = parts!(w);
    let me = actors.players.get_mut(&P).expect("the player");
    let hostages = Default::default();
    let smokes = Default::default();
    crate::player::statusbar::update_status_bar(
        actors.hooks,
        &mut w.eng,
        actors.ids,
        P,
        me,
        &Default::default(),
        &hostages,
        &smokes,
    );
    assert_eq!(times(&log, P), 1);
    w.eng.cvar_register("sv_cheats", "1", 0);
    w.eng.ent_mut(P).expect("the player").impulse = 204;
    let mut actors = parts!(w);
    crate::player::impulse::impulse_commands(&mut w.game.state, &mut actors, &mut w.eng, P);
    assert_eq!(times(&log, P), 300);
}

/// IsPlayer first, and IsNetClient only of a player.
#[test]
fn k1_a_point_command_asks_who_used_it() {
    for player in [false, true] {
        let mut w = world();
        let order = Log::default();
        answer!(w, order, is_player, |_a| "player", player);
        answer!(w, order, is_net_client, |_a| "net", true);
        let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
        let players = &w.game.players;
        let state = &w.game.state;
        crate::point_command::client_use(hooks, state, players, &mut w.eng, 9, Some(P));
        let asked: &[&str] = if player {
            &["player", "net"]
        } else {
            &["player"]
        };
        assert_eq!(*order.lock().expect("the log"), asked);
    }
}

#[test]
fn k1_a_touch_and_a_team_test_ask_who_is_a_player() {
    for player in [false, true] {
        let mut w = world();
        let order = Log::default();
        answer!(w, order, is_player, |_a| "player", player);
        let trigger = entity(&mut w, "trigger_gravity");
        w.eng.ent_mut(trigger).expect("the trigger").gravity = 0.25;
        let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
        crate::trigger_misc::gravity_touch(&mut w.eng, hooks, trigger, P);
        assert_eq!(*order.lock().expect("the log"), ["player"]);
        let gravity = w.eng.ent(P).expect("the toucher").gravity;
        assert_eq!(gravity == 0.25, player, "the answer is used");
    }
}

#[test]
fn k1_a_plat_asks_whether_who_stands_on_it_lives() {
    for alive in [false, true] {
        let mut w = world();
        let order = Log::default();
        answer!(w, order, is_alive, |_a| "alive", alive);
        let trigger = entity(&mut w, "trigger_multiple");
        let plat = entity(&mut w, "func_plat");
        w.game.state.plat_triggers.insert(trigger, plat);
        let top = crate::toggle::ToggleState::AtTop;
        w.game.state.toggles.entry(plat).or_default().state = top;
        let mut actors = parts!(w);
        let state = &mut w.game.state;
        crate::plats::plat_trigger_touch(state, &mut actors, &mut w.eng, trigger, P);
        assert_eq!(*order.lock().expect("the log"), ["alive"]);
        let held = w.eng.ent(plat).expect("the plat").nextthink > 0.0;
        assert_eq!(held, alive, "the answer is used");
    }
}

#[test]
fn k1_a_pickup_asks_once_whether_the_player_is_a_bot() {
    for bot in [false, true] {
        let mut w = world();
        let order = Log::default();
        let item = w.give("weapon_ak47");
        answer!(w, order, is_bot, |_a| "bot", bot);
        let player = w.game.players.remove(&P).expect("the player");
        let hooks = w.game.combat_hooks.get_mut().expect("the hooks");
        let id = crate::weapons::WeaponId::Ak47;
        let state = &w.game.state;
        let can = crate::weapons::inventory::can_have_player_item(
            state, &mut w.eng, P, &player, item, id, hooks,
        );
        assert_eq!(*order.lock().expect("the log"), ["bot"]);
        // No `bot_allow_` cvar is registered, so a bot may use no rifle.
        assert_eq!(can, !bot, "the answer is used");
    }
}
