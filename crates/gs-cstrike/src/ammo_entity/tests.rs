use gs_hooks::surface::{CvarRef, GameDll};

use super::*;
use crate::armoury::tests::{body_of, entity, two_players};
use crate::consts::CHAN_WEAPON;
use crate::double::Double;
use crate::items::EF_MUZZLEFLASH;
use crate::player::usermsg::Msg;
use crate::Game;

/// A map's ammo entity of class `class`, in a fresh edict.
fn ammo(game: &mut Game, eng: &mut Double, class: &str, extra: &[(&str, &str)]) -> u16 {
    let ent = eng.create_entity().expect("a free edict");
    // The engine's ED_ParseEdict sets the classname (spawn.rs); the double does not.
    eng.ent_mut(ent).expect("the edict").classname = class.to_string();
    let mut keys = vec![("classname", class), ("origin", "2000 0 0")];
    keys.extend_from_slice(extra);
    entity(game, eng, ent, &keys);
    ent
}

/// Pins CBasePlayerAmmo::DefaultTouch and AddAmmo: an ammo_9mm gives the 30 rounds of its buy clip,
/// AmmoPickup goes out and the 9mmclip1 sound plays from the ammo. It then hides and materializes
/// mp_ammo_respawn_time later with the respawn sound.
#[test]
fn ammo_gives_its_buy_clip_and_respawns_after_mp_ammo_respawn_time() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    eng.cvar_set_float(CvarRef::Name("mp_ammo_respawn_time"), 7.0);
    eng.set_time(5.0);
    let clip = ammo(&mut game, &mut eng, "ammo_9mm", &[]);
    assert_eq!(game.state.kind(clip), Some(Kind::Ammo));
    let index = game.state.registry.ammo_index(Some("9mm"));
    let before = game.players[&1].ammo[index as usize];
    eng.sent.clear();
    eng.sounds.clear();

    game.touch(&mut eng, clip, 1);

    assert_eq!(game.players[&1].ammo[index as usize], before + 30);
    assert_eq!(
        body_of(&game, &eng, Msg::AmmoPickup),
        Some(vec![index as u8, 30])
    );
    let s = eng
        .sounds
        .iter()
        .find(|s| s.2 == "items/9mmclip1.wav")
        .expect("the clip sound");
    assert_eq!((s.0, s.1), (clip, CHAN_ITEM));
    let v = eng.ent(clip).expect("the ammo stays");
    assert_ne!(v.effects & EF_NODRAW, 0);
    assert_eq!(v.nextthink, 12.0);

    eng.set_time(12.0);
    eng.sounds.clear();
    game.think(&mut eng, clip);
    let s = eng
        .sounds
        .iter()
        .find(|s| s.2 == "items/suitchargeok1.wav")
        .expect("the respawn sound");
    assert_eq!((s.0, s.1, s.6), (clip, CHAN_WEAPON, 150));
    let v = eng.ent(clip).expect("the ammo");
    assert_eq!(v.effects & EF_NODRAW, 0);
    assert_ne!(v.effects & EF_MUZZLEFLASH, 0);
    assert!(game.state.ammo[&clip].touch);
}

/// Pins the refusal of AddAmmo: a player whose 9mm is at its carry limit gets nothing, no message
/// goes out, and the ammo stays.
#[test]
fn ammo_is_refused_when_the_player_is_full() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    let clip = ammo(&mut game, &mut eng, "ammo_9mm", &[]);
    let index = game.state.registry.ammo_index(Some("9mm")) as usize;
    let max = game.state.registry.max_ammo_carry("9mm");
    game.players.get_mut(&1).expect("player 1").ammo[index] = max;
    eng.sent.clear();
    eng.sounds.clear();

    game.touch(&mut eng, clip, 1);

    assert_eq!(game.players[&1].ammo[index], max);
    assert!(body_of(&game, &eng, Msg::AmmoPickup).is_none());
    assert!(eng.sounds.is_empty());
    assert_eq!(eng.ent(clip).expect("the ammo").effects & EF_NODRAW, 0);
    assert!(game.state.ammo[&clip].touch);
}

/// Pins CBasePlayerAmmo::Spawn and DefaultTouch: a map's ammo lies there until somebody takes it.
/// Only ammo with SF_NORESPAWN removes itself 2 seconds after its spawn, and a tenth of a second
/// after a player, its owner from then on, takes it.
#[test]
fn only_ammo_that_does_not_respawn_removes_itself() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    eng.set_time(3.0);
    let clip = ammo(&mut game, &mut eng, "ammo_9mm", &[]);
    assert_eq!(eng.ent(clip).expect("the ammo").nextthink, 0.0);
    let once = ("spawnflags", "1073741824");
    let clip = ammo(&mut game, &mut eng, "ammo_9mm", &[once]);
    assert_eq!(eng.ent(clip).expect("the ammo").nextthink, 5.0);
    eng.set_time(5.0);
    game.think(&mut eng, clip);
    assert!(eng.marked_for_removal(clip));

    let shells = ammo(&mut game, &mut eng, "ammo_buckshot", &[once]);
    assert_eq!(
        eng.ent(shells).expect("the shells").model,
        "models/w_shotbox.mdl"
    );
    let index = game.state.registry.ammo_index(Some("buckshot"));
    eng.sent.clear();
    game.touch(&mut eng, shells, 1);
    assert_eq!(
        body_of(&game, &eng, Msg::AmmoPickup),
        Some(vec![index as u8, 8])
    );
    let v = eng.ent(shells).expect("the shells");
    assert_eq!((v.nextthink, v.owner), (5.1, Some(1)));
    assert!(!game.state.ammo[&shells].touch);
}

/// A later ammo entity sees the installed training rules, not the construction slot that
/// ServerActivate took. Even SF_NORESPAWN ammo therefore has no removal think.
#[test]
fn a_training_ammo_entity_created_after_activation_stays() {
    let mut game = Game::default();
    let mut eng = Double::new(16);
    eng.cvar_set_float(CvarRef::Name("deathmatch"), 0.0);
    game.game_init(&mut eng);
    entity(&mut game, &mut eng, 0, &[("classname", "worldspawn")]);
    game.server_activate(&mut eng, 1);
    let clip = ammo(
        &mut game,
        &mut eng,
        "ammo_9mm",
        &[("spawnflags", "1073741824")],
    );

    assert_eq!(eng.ent(clip).expect("the ammo").nextthink, 0.0);
}
