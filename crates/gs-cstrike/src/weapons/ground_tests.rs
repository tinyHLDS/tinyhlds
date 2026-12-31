//! Tests of a weapon that lies on the ground, through the game loop: the fall, the pickup, the
//! respawn of a map's weapon and the automatic switch to a new weapon.

use gs_hooks::surface::{CvarRef, EngineApi, GameDll};

use crate::consts::{
    CHAN_VOICE, CHAN_WEAPON, EF_NODRAW, IN_ATTACK, SF_NORESPAWN, SOLID_BBOX, SOLID_TRIGGER,
};
use crate::double::Double;
use crate::items::EF_MUZZLEFLASH;
use crate::multiplay::Rules;
use crate::player::FL_ONGROUND;
use crate::weaponbox_tests::spawn_ct;
use crate::weapons::inventory::give_named_item;
use crate::Game;

/// A spawned CT, who holds a knife and a USP.
fn one_player() -> (Game, Double) {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    spawn_ct(&mut game, &mut eng);
    eng.sounds.clear();
    eng.set_time(10.0);
    (game, eng)
}

/// A weapon of the map, as the entity lump names it.
fn map_weapon(game: &mut Game, eng: &mut Double, classname: &str) -> u16 {
    let ent = eng.create_entity().expect("a free edict");
    for (key, value) in [
        ("classname", classname),
        ("origin", "8 16 32"),
        ("angles", "5 90 7"),
    ] {
        game.key_value(eng, ent, key, value);
    }
    game.spawn(eng, ent);
    ent
}

/// Runs the think that is due.
fn think(game: &mut Game, eng: &mut Double, ent: u16) {
    let due = eng.ent(ent).expect("the weapon").nextthink;
    eng.set_time(due);
    game.think(eng, ent);
}

fn land(game: &mut Game, eng: &mut Double, ent: u16) {
    eng.ent_mut(ent).expect("the weapon").flags |= FL_ONGROUND;
    think(game, eng, ent);
}

fn give(game: &mut Game, eng: &mut Double, classname: &str) -> u16 {
    give_named_item(
        &mut game.state,
        eng,
        &game.ids,
        &game.rules,
        &mut game.players,
        1,
        classname,
        &Default::default(),
    )
    .expect("the weapon is given")
}

/// FallThink looks every tenth of a second whether the weapon has landed. A landed map weapon lies
/// flat, is a trigger and stays for good, without a sound.
#[test]
fn a_map_weapon_lands_flat_and_stays() {
    let (mut game, mut eng) = one_player();
    let gun = map_weapon(&mut game, &mut eng, "weapon_ak47");
    think(&mut game, &mut eng, gun);
    let v = eng.ent(gun).expect("the gun");
    assert_eq!(v.nextthink, eng.time() + 0.1);
    assert_eq!((v.solid, v.angles), (SOLID_BBOX, [5.0, 90.0, 7.0]));

    land(&mut game, &mut eng, gun);

    let v = eng.ent(gun).expect("the gun");
    assert_eq!((v.solid, v.angles), (SOLID_TRIGGER, [0.0, 90.0, 0.0]));
    assert!(eng.sounds.is_empty());
    think(&mut game, &mut eng, gun);
    assert!(eng.ent(gun).is_some() && !eng.removed.contains(&gun));
}

/// A weapon that does not respawn goes a second after it landed, and it clatters when it has an
/// owner.
#[test]
fn a_weapon_without_respawn_clatters_and_goes_after_a_second() {
    let (mut game, mut eng) = one_player();
    let gun = map_weapon(&mut game, &mut eng, "weapon_ak47");
    let v = eng.ent_mut(gun).expect("the gun");
    v.spawnflags |= SF_NORESPAWN;
    v.owner = Some(1);

    land(&mut game, &mut eng, gun);

    let (ent, channel, sample, .., pitch) = eng.sounds[0].clone();
    assert_eq!(
        (ent, channel, sample.as_str()),
        (gun, CHAN_VOICE, "items/weapondrop1.wav")
    );
    assert!((95..=124).contains(&pitch));
    assert_eq!(eng.ent(gun).expect("the gun").nextthink, eng.time() + 1.0);
    assert!(game.state.weapons.get(gun).expect("the gun").touch);
    think(&mut game, &mut eng, gun);
    assert!(eng.removed.contains(&gun));

    // A weapon that cannot be dropped is out of reach for that second.
    let knife = map_weapon(&mut game, &mut eng, "weapon_knife");
    eng.ent_mut(knife).expect("the knife").spawnflags |= SF_NORESPAWN;
    land(&mut game, &mut eng, knife);
    assert!(!game.state.weapons.get(knife).expect("the knife").touch);
}

/// Outside multiplayer Materialize clears its think after making the weapon touchable. A no-respawn
/// map weapon therefore stays in a training map.
#[test]
fn a_training_weapon_without_respawn_stays_touchable() {
    let (mut game, mut eng) = one_player();
    game.rules = Rules::training(&mut eng, game.cvars);
    let gun = map_weapon(&mut game, &mut eng, "weapon_ak47");
    eng.ent_mut(gun).expect("the weapon").spawnflags |= SF_NORESPAWN;

    land(&mut game, &mut eng, gun);

    let weapon = game.state.weapons.get(gun).expect("the weapon");
    assert!(weapon.touch);
    assert_eq!(weapon.think, crate::weapons::base::Think::None);
}

/// CheckRespawn and Respawn: a taken map weapon leaves an invisible copy, which comes back after
/// mp_weapon_respawn_time.
#[test]
fn a_taken_map_weapon_respawns_after_mp_weapon_respawn_time() {
    let (mut game, mut eng) = one_player();
    eng.cvar_set_float(CvarRef::Name("mp_weapon_respawn_time"), 5.0);
    let gun = map_weapon(&mut game, &mut eng, "weapon_ak47");
    land(&mut game, &mut eng, gun);

    game.touch(&mut eng, gun, 1);

    assert_eq!(game.players[&1].items[1], Some(gun));
    let copy = (0..64)
        .find(|&e| e != gun && eng.ent(e).is_some_and(|v| v.classname == "weapon_ak47"))
        .expect("the copy");
    let v = eng.ent(copy).expect("the copy");
    assert_eq!((v.origin, v.angles), ([8.0, 16.0, 32.0], [0.0, 90.0, 0.0]));
    assert_ne!(v.effects & EF_NODRAW, 0);
    assert_eq!(v.nextthink, eng.time() + 5.0);
    assert!(!game.state.weapons.get(copy).expect("the copy").touch);

    eng.sounds.clear();
    think(&mut game, &mut eng, copy);

    let v = eng.ent(copy).expect("the copy");
    assert_eq!(v.effects & (EF_NODRAW | EF_MUZZLEFLASH), EF_MUZZLEFLASH);
    assert_eq!(v.solid, SOLID_TRIGGER);
    let (ent, channel, sample, .., pitch) = eng.sounds[0].clone();
    assert_eq!(
        (ent, channel, sample.as_str(), pitch),
        (copy, CHAN_WEAPON, "items/suitchargeok1.wav", 150)
    );
    assert!(game.state.weapons.get(copy).expect("the copy").touch);
}

/// FlWeaponTryRespawn: a grenade waits while the map has fewer than 100 free entities, and its wait
/// is counted from the time twice.
#[test]
fn a_grenade_does_not_respawn_into_a_full_world() {
    let (mut game, mut eng) = one_player();
    let nade = map_weapon(&mut game, &mut eng, "weapon_hegrenade");
    land(&mut game, &mut eng, nade);
    game.touch(&mut eng, nade, 1);
    let copy = (0..64)
        .find(|&e| {
            e != nade
                && eng
                    .ent(e)
                    .is_some_and(|v| v.classname == "weapon_hegrenade")
        })
        .expect("the copy");
    eng.entity_count = (800, 900);

    think(&mut game, &mut eng, copy);

    let now = eng.time();
    let v = eng.ent(copy).expect("the copy");
    assert_ne!(v.effects & EF_NODRAW, 0);
    assert_eq!(v.nextthink, now + now + 20.0);

    eng.entity_count = (799, 900);
    think(&mut game, &mut eng, copy);
    assert_eq!(eng.ent(copy).expect("the copy").effects & EF_NODRAW, 0);
}

/// `_cl_autowepswitch` of the userinfo: 0 never switches to a new weapon, 2 only while the player
/// does not attack, and 1 or nothing always.
#[test]
fn the_client_chooses_the_automatic_switch() {
    for (info, buttons, switches) in [
        ("\\name\\a", IN_ATTACK, true),
        ("\\name\\a\\_cl_autowepswitch\\1", IN_ATTACK, true),
        ("\\name\\a\\_cl_autowepswitch\\0", 0, false),
        ("\\name\\a\\_cl_autowepswitch\\2", 0, true),
        ("\\name\\a\\_cl_autowepswitch\\2", IN_ATTACK, false),
    ] {
        let (mut game, mut eng) = one_player();
        game.client_user_info_changed(&mut eng, 1, info);
        game.players.get_mut(&1).expect("client 1").button_last = buttons;
        let gun = give(&mut game, &mut eng, "weapon_ak47");
        assert_eq!(game.players[&1].active == Some(gun), switches, "{info}");
    }
}

/// Under water a weapon that fires there replaces one that does not, whatever they weigh, and a
/// weapon that does not fire there is neither switched to nor the next best one.
#[test]
fn under_water_the_switch_goes_to_a_weapon_that_fires_there() {
    let (mut game, mut eng) = one_player();
    let usp = game.players[&1].items[2];
    let famas = give(&mut game, &mut eng, "weapon_famas");
    assert_eq!(game.players[&1].active, Some(famas));
    eng.ent_mut(1).expect("client 1").waterlevel = 3;
    let ak47 = give(&mut game, &mut eng, "weapon_ak47");
    assert_eq!(game.players[&1].active, Some(ak47));
    give(&mut game, &mut eng, "weapon_m3");
    assert_eq!(game.players[&1].active, Some(ak47));
    assert!(game.client_command(&mut eng, 1, "drop"));
    assert_eq!(game.players[&1].active, usp);
}

#[test]
fn k1_the_respawn_of_a_taken_weapon_is_an_event() {
    for block in [false, true] {
        let (mut game, mut eng) = one_player();
        if block {
            game.combat_hooks_mut()
                .item_respawn
                .on_pre(gs_hooks::PRIORITY_DEFAULT, |_, _, _| {
                    gs_hooks::Status::Supercede(())
                });
        }
        let gun = map_weapon(&mut game, &mut eng, "weapon_ak47");
        land(&mut game, &mut eng, gun);
        game.touch(&mut eng, gun, 1);
        let copy =
            (0..64).any(|e| e != gun && eng.ent(e).is_some_and(|v| v.classname == "weapon_ak47"));
        assert_eq!(copy, !block);
    }
}
