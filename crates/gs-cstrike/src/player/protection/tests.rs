//! Tests of the spawn protection through the game loop.

use gs_hooks::surface::{CvarRef, EngineApi, GameDll, MsgDest, TraceResult};

use crate::combat::damage::player_take_damage;
use crate::combat::trace_attack::{trace_attack, Hit, HITGROUP_HEAD};
use crate::consts::{
    DMG_BULLET, DMG_EXPLOSION, DMG_FALL, IN_ATTACK, IN_ATTACK2, IN_DUCK, IN_FORWARD, IN_JUMP,
    IN_RELOAD, IN_USE, RENDER_NORMAL, RENDER_TRANS_ADD,
};
use crate::double::Double;
use crate::hostage::tests::{join, map, started, CT, T};
use crate::player::usermsg::Msg;
use crate::player::FL_SPECTATOR;
use crate::Game;

/// The StatusIcon bodies: the icon blinks, and goes.
const FLASH: &[u8] = b"\x02suithelmet_full\0\x00\xa0\x00";
const HIDE: &[u8] = b"\x00suithelmet_full\0";
const WORLD: u16 = 0;

/// A round that starts at 4.0 with `cvars`, and 5 seconds of protection for a CT and a Terrorist.
fn protected(cvars: &[(&str, &str)]) -> (Game, Double) {
    let mut eng = Double::new(40);
    eng.cvar_register("mp_respawn_immunitytime", "5", 0);
    eng.cvar_register("violence_ablood", "1", 0);
    for (name, value) in cvars {
        eng.cvar_register(name, value, 0);
    }
    let mut game = Game::default();
    started(&mut game, &mut eng);
    (game, eng)
}

/// The icon messages of the protection that went to `ent`.
fn icons(game: &Game, eng: &Double, ent: u16) -> Vec<Vec<u8>> {
    let icon = game.ids.get(Msg::StatusIcon);
    eng.sent
        .iter()
        .filter(|(dest, kind, _)| *kind == icon && matches!(dest, MsgDest::One(e) if *e == ent))
        .map(|(_, _, body)| body.clone())
        .filter(|body| body.windows(15).any(|w| w == b"suithelmet_full"))
        .collect()
}

fn look(eng: &Double, ent: u16) -> (i32, f32) {
    let v = eng.ent(ent).expect("a player");
    (v.rendermode, v.renderamt)
}

const GLOWS: (i32, f32) = (RENDER_TRANS_ADD, 100.0);
const PLAIN: (i32, f32) = (RENDER_NORMAL, 255.0);

/// Whether 10 points of damage from `attacker` reach the CT.
fn hurts(game: &mut Game, eng: &mut Double, attacker: u16, bits: i32) -> bool {
    let health = eng.ent(CT).expect("a player").health;
    let (state, mut actors) = game.split();
    player_take_damage(state, &mut actors, eng, CT, attacker, attacker, 10.0, bits);
    eng.ent(CT).expect("a player").health < health
}

/// Whether a head shot of `attacker` leaves anything: damage in the queue, the hit group, blood,
/// the kick of the view.
fn shot_lands(game: &mut Game, eng: &mut Double, attacker: u16) -> bool {
    eng.sent.clear();
    let tr = TraceResult {
        fraction: 0.5,
        hit: CT,
        hitgroup: HITGROUP_HEAD,
        ..TraceResult::default()
    };
    let hit = Hit {
        attacker,
        damage: 5.0,
        dir: [1.0, 0.0, 0.0],
        tr: &tr,
        bits: DMG_BULLET,
    };
    let (state, mut actors) = game.split();
    trace_attack(state, &mut actors, eng, CT, &hit);
    let queued = game.state.multi_damage.entity == Some(CT);
    let marked = game.players[&CT].last_hit_group == HITGROUP_HEAD;
    let punched = eng.ent(CT).expect("a player").punchangle != [0.0; 3];
    let bled = !eng.sent.is_empty();
    assert!([marked, punched, bled]
        .iter()
        .all(|&effect| effect == queued));
    queued
}

/// A frame of the CT at `time` with `buttons` newly down.
fn frame(game: &mut Game, eng: &mut Double, time: f32, buttons: i32) {
    eng.set_time(time);
    eng.ent_mut(CT).expect("a player").button = buttons;
    game.player_pre_think(eng, CT);
}

/// SetSpawnProtection: the spawn makes the player glow and blinks its icon, to that player only.
#[test]
fn a_spawn_shows_the_protection() {
    let mut eng = Double::new(40);
    eng.cvar_register("mp_respawn_immunitytime", "5", 0);
    let mut game = Game::default();
    map(&mut game, &mut eng);
    eng.set_time(1.0);
    game.start_frame(&mut eng);
    join(&mut game, &mut eng, CT, "2");
    assert_eq!(icons(&game, &eng, CT), [FLASH]);
    assert_eq!(look(&eng, CT), GLOWS);
}

/// The guards of TakeDamage and TraceAttack: players and falls do nothing, the world still hurts,
/// and so does a spectator, who is no player.
#[test]
fn players_and_falls_do_not_hurt_a_protected_player() {
    let (mut game, mut eng) = protected(&[]);
    for bits in [DMG_BULLET, DMG_EXPLOSION, 0] {
        assert!(!hurts(&mut game, &mut eng, T, bits), "{bits}");
    }
    assert!(!hurts(&mut game, &mut eng, CT, DMG_FALL));
    assert!(!hurts(&mut game, &mut eng, WORLD, DMG_FALL));
    assert!(hurts(&mut game, &mut eng, WORLD, 0));
    assert!(!shot_lands(&mut game, &mut eng, T));

    // The last moment of the 5 seconds still counts, the next one does not.
    eng.set_time(9.0);
    assert!(!hurts(&mut game, &mut eng, T, DMG_BULLET));
    eng.set_time(9.01);
    assert!(hurts(&mut game, &mut eng, T, DMG_BULLET));
    assert!(shot_lands(&mut game, &mut eng, T));

    let (mut game, mut eng) = protected(&[]);
    eng.ent_mut(T).expect("a player").flags |= FL_SPECTATOR;
    assert!(hurts(&mut game, &mut eng, T, DMG_BULLET));
}

/// PreThink: the end of the time takes the look and the icon away, once.
#[test]
fn the_protection_ends_with_its_time() {
    let (mut game, mut eng) = protected(&[]);
    frame(&mut game, &mut eng, 9.0, 0);
    assert_eq!(look(&eng, CT), GLOWS);
    assert!(icons(&game, &eng, CT).is_empty());
    frame(&mut game, &mut eng, 9.01, 0);
    frame(&mut game, &mut eng, 9.02, 0);
    assert_eq!(look(&eng, CT), PLAIN);
    assert_eq!(icons(&game, &eng, CT), [HIDE]);
}

/// mp_respawn_immunity_force_unset: 1 ends the protection at a move or an attack, 2 at an attack,
/// any other value at none.
#[test]
fn a_button_ends_the_protection_as_force_unset_says() {
    let attacks = vec![IN_ATTACK, IN_ATTACK2];
    let active = vec![IN_ATTACK, IN_ATTACK2, IN_JUMP, IN_DUCK, IN_FORWARD];
    for (unset, enders) in [
        ("0", vec![]),
        ("1", active.clone()),
        ("1.5", vec![]),
        ("2", attacks),
        ("3", vec![]),
    ] {
        for &button in active.iter().chain(&[IN_USE, IN_RELOAD]) {
            let (mut game, mut eng) = protected(&[("mp_respawn_immunity_force_unset", unset)]);
            frame(&mut game, &mut eng, 5.0, button);
            let ends = enders.contains(&button);
            let case = format!("force_unset {unset}, button {button:#x}");
            assert_eq!(hurts(&mut game, &mut eng, T, DMG_BULLET), ends, "{case}");
            assert_eq!(look(&eng, CT) == PLAIN, ends, "{case}");
        }
    }
}

/// mp_respawn_immunity_effects 0: the protection holds and nothing shows it.
#[test]
fn without_effects_the_protection_is_not_seen() {
    let (mut game, mut eng) = protected(&[("mp_respawn_immunity_effects", "0")]);
    assert_ne!(look(&eng, CT), GLOWS);
    assert!(!hurts(&mut game, &mut eng, T, DMG_BULLET));
    frame(&mut game, &mut eng, 10.0, 0);
    assert!(icons(&game, &eng, CT).is_empty());
    assert!(hurts(&mut game, &mut eng, T, DMG_BULLET));
}

/// RemoveSpawnProtection: a look that changed since the spawn stays.
#[test]
fn a_look_that_changed_since_the_spawn_stays() {
    let (mut game, mut eng) = protected(&[]);
    eng.ent_mut(CT).expect("a player").renderamt = 50.0;
    frame(&mut game, &mut eng, 10.0, 0);
    assert_eq!(look(&eng, CT), (RENDER_TRANS_ADD, 50.0));
    assert_eq!(icons(&game, &eng, CT), [HIDE]);
}

/// OnKilled, and Reset: a death and a score reset end it.
#[test]
fn a_death_and_a_match_restart_end_the_protection() {
    let (mut game, mut eng) = protected(&[]);
    game.client_kill(&mut eng, CT);
    assert_eq!(look(&eng, CT), PLAIN);
    assert_eq!(icons(&game, &eng, CT), [HIDE]);

    let (mut game, mut eng) = protected(&[]);
    eng.cvar_set_string(CvarRef::Name("sv_restart"), "1");
    for time in [5.1, 6.2, 6.3, 7.4] {
        eng.set_time(time);
        game.start_frame(&mut eng);
    }
    assert_eq!(icons(&game, &eng, CT), [HIDE, FLASH]);
}
