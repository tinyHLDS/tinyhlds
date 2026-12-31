use gs_hooks::surface::GameDll;

use super::*;
use crate::armoury::tests::two_players;
use crate::double::Double;
use crate::object_caps::{object_caps, FCAP_CONTINUOUS_USE};
use crate::Game;

/// A charger of class `class` with `extra` keys, in a fresh edict.
fn charger(game: &mut Game, eng: &mut Double, class: &str, extra: &[(&str, &str)]) -> u16 {
    let ent = eng.create_entity().expect("a free edict");
    game.key_value(eng, ent, "classname", class);
    game.key_value(eng, ent, "model", "*1");
    for (k, v) in extra {
        game.key_value(eng, ent, k, v);
    }
    assert!(game.spawn(eng, ent));
    ent
}

fn sounds_of(eng: &Double, ent: u16) -> Vec<(i32, String, f32, i32)> {
    eng.sounds
        .iter()
        .filter(|s| s.0 == ent)
        .map(|s| (s.1, s.2.clone(), s.3, s.5))
        .collect()
}

fn health_use(game: &mut Game, eng: &mut Double, ent: u16, player: u16) {
    health_charger_use(&mut game.state, eng, ent, Some(player), &Default::default());
}

fn suit_use(game: &mut Game, eng: &mut Double, ent: u16, activator: Option<u16>) {
    recharge_use(
        &mut game.state,
        &mut game.players,
        eng,
        ent,
        activator,
        &Default::default(),
    );
}

/// Pins CWallHealth::Use: the first use plays medshot4 and gives one health, a use within a tenth
/// of a second gives nothing, and a use 0.56 seconds after the first starts the medcharge4 loop.
/// Each use sets Off a quarter second ahead on the charger's clock, and Off stops the loop. The
/// charger is used while the key is held.
#[test]
fn the_health_charger_gives_one_health_a_tenth_of_a_second() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    let ent = charger(&mut game, &mut eng, "func_healthcharger", &[]);
    assert_eq!(object_caps(&game.state, &eng, ent), FCAP_CONTINUOUS_USE);
    assert_eq!(game.state.chargers[&ent].juice, 50);
    eng.ent_mut(1).expect("player 1").health = 90.0;
    eng.ent_mut(ent).expect("the charger").ltime = 3.0;
    eng.set_time(10.0);
    eng.sounds.clear();

    health_use(&mut game, &mut eng, ent, 1);
    assert_eq!(eng.ent(1).expect("player 1").health, 91.0);
    assert_eq!(
        sounds_of(&eng, ent),
        vec![(CHAN_ITEM, "items/medshot4.wav".to_string(), VOL_NORM, 0)]
    );
    assert_eq!(eng.ent(ent).expect("the charger").nextthink, 3.25);
    assert_eq!(game.state.chargers[&ent].juice, 49);

    eng.set_time(10.05);
    health_use(&mut game, &mut eng, ent, 1);
    assert_eq!(eng.ent(1).expect("player 1").health, 91.0);

    eng.set_time(10.6);
    eng.sounds.clear();
    health_use(&mut game, &mut eng, ent, 1);
    assert_eq!(eng.ent(1).expect("player 1").health, 92.0);
    assert_eq!(
        sounds_of(&eng, ent),
        vec![(CHAN_STATIC, "items/medcharge4.wav".to_string(), VOL_NORM, 0)]
    );

    eng.sounds.clear();
    game.think(&mut eng, ent);
    assert_eq!(
        sounds_of(&eng, ent),
        vec![(
            CHAN_STATIC,
            "items/medcharge4.wav".to_string(),
            0.0,
            SND_STOP
        )]
    );
    assert_eq!(game.state.chargers[&ent].on, 0);
    assert_eq!(game.state.chargers[&ent].think, ChargerThink::None);
}

/// Pins the empty charger and FlHealthChargerRechargeTime: a use of an empty charger sets frame 1
/// and Off, which sets Recharge 60 seconds ahead on the charger's clock, and plays medshotno1 at
/// most every 0.62 seconds. A later use does not call Off again, so the refill stays where it was.
/// Recharge plays medshot4, refills 50 and sets frame 0. A player with no suit gets the deny sound.
#[test]
fn an_empty_health_charger_denies_and_recharges_after_60_seconds() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    let ent = charger(&mut game, &mut eng, "func_healthcharger", &[]);
    game.state.chargers.get_mut(&ent).expect("the row").juice = 0;
    eng.set_time(10.0);
    eng.sounds.clear();

    health_use(&mut game, &mut eng, ent, 1);
    let v = eng.ent(ent).expect("the charger");
    assert_eq!(v.frame, 1.0);
    assert_eq!(v.nextthink, 60.0);
    assert_eq!(game.state.chargers[&ent].think, ChargerThink::Recharge);
    assert_eq!(
        sounds_of(&eng, ent),
        vec![(CHAN_ITEM, "items/medshotno1.wav".to_string(), VOL_NORM, 0)]
    );

    // A use 0.3 seconds later plays no sound, and the refill does not move.
    eng.set_time(10.3);
    eng.ent_mut(ent).expect("the charger").ltime = 0.3;
    eng.sounds.clear();
    health_use(&mut game, &mut eng, ent, 1);
    assert!(sounds_of(&eng, ent).is_empty());
    assert_eq!(eng.ent(ent).expect("the charger").nextthink, 60.0);

    game.think(&mut eng, ent);
    assert_eq!(game.state.chargers[&ent].juice, 50);
    assert_eq!(eng.ent(ent).expect("the charger").frame, 0.0);
    assert_eq!(
        sounds_of(&eng, ent),
        vec![(CHAN_ITEM, "items/medshot4.wav".to_string(), VOL_NORM, 0)]
    );

    eng.ent_mut(2).expect("player 2").weapons &= !WEAPON_SUIT_BIT;
    eng.ent_mut(2).expect("player 2").health = 50.0;
    eng.set_time(20.0);
    eng.sounds.clear();
    health_use(&mut game, &mut eng, ent, 2);
    assert_eq!(eng.ent(2).expect("player 2").health, 50.0);
    assert_eq!(sounds_of(&eng, ent)[0].1, "items/medshotno1.wav");
}

/// Pins CRecharge::Use: one armor a tenth of a second at the volume 0.85, suitchargeok1 then the
/// suitcharge1 loop, and 30 juice. Empty, the deny sound is suitchargeno1 and the refill comes
/// after the map's dmdelay.
#[test]
fn the_suit_charger_gives_one_armor_and_refills_after_its_delay() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    // The engine's ED_ParseEdict sets the classname the original test reads; the double does not.
    eng.ent_mut(1).expect("player 1").classname = "player".to_string();
    let ent = charger(&mut game, &mut eng, "func_recharge", &[("dmdelay", "5")]);
    assert_eq!(object_caps(&game.state, &eng, ent), FCAP_CONTINUOUS_USE);
    assert_eq!(game.state.chargers[&ent].juice, 30);
    eng.set_time(10.0);
    eng.sounds.clear();

    suit_use(&mut game, &mut eng, ent, Some(1));
    assert_eq!(eng.ent(1).expect("player 1").armorvalue, 1.0);
    assert_eq!(
        sounds_of(&eng, ent),
        vec![(CHAN_ITEM, "items/suitchargeok1.wav".to_string(), 0.85, 0)]
    );
    eng.set_time(10.6);
    eng.sounds.clear();
    suit_use(&mut game, &mut eng, ent, Some(1));
    assert_eq!(eng.ent(1).expect("player 1").armorvalue, 2.0);
    assert_eq!(
        sounds_of(&eng, ent),
        vec![(CHAN_STATIC, "items/suitcharge1.wav".to_string(), 0.85, 0)]
    );
    assert_eq!(game.state.chargers[&ent].juice, 28);

    game.state.chargers.get_mut(&ent).expect("the row").juice = 0;
    eng.set_time(11.0);
    eng.sounds.clear();
    suit_use(&mut game, &mut eng, ent, Some(1));
    assert_eq!(eng.ent(ent).expect("the charger").nextthink, 5.0);
    assert_eq!(
        sounds_of(&eng, ent),
        vec![
            (
                CHAN_STATIC,
                "items/suitcharge1.wav".to_string(),
                0.0,
                SND_STOP
            ),
            (CHAN_ITEM, "items/suitchargeno1.wav".to_string(), 0.85, 0),
        ]
    );
    eng.sounds.clear();
    game.think(&mut eng, ent);
    assert_eq!(game.state.chargers[&ent].juice, 30);
    assert!(sounds_of(&eng, ent).is_empty());

    // A non-player activator is ignored.
    suit_use(&mut game, &mut eng, ent, Some(ent));
    assert_eq!(game.state.chargers[&ent].juice, 30);
}

/// Pins CWallHealth::Use, reached by FireTargets: the activator is a player by its entvars, so a
/// fired charger heals the player it is passed, and a spectator (IsPlayer false) or a non-player
/// gets nothing.
#[test]
fn a_fired_health_charger_heals_its_player_activator() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    let ent = charger(
        &mut game,
        &mut eng,
        "func_healthcharger",
        &[("targetname", "hc")],
    );
    eng.ent_mut(1).expect("player 1").health = 90.0;
    eng.set_time(10.0);

    let (state, mut actors) = game.split();
    crate::fire::fire_targets(
        state,
        &mut actors,
        &mut eng,
        "hc",
        Some(1),
        None,
        crate::kind::UseType::Toggle,
    );
    assert_eq!(eng.ent(1).expect("player 1").health, 91.0);
    assert_eq!(game.state.chargers[&ent].juice, 49);

    eng.set_time(11.0);
    eng.ent_mut(1).expect("player 1").flags |= crate::consts::FL_SPECTATOR;
    health_use(&mut game, &mut eng, ent, 1);
    health_use(&mut game, &mut eng, ent, ent);
    assert_eq!(eng.ent(1).expect("player 1").health, 91.0);
    assert_eq!(game.state.chargers[&ent].juice, 49);
}

/// The map's `health` is the juice of a health charger and its `armorvalue` is the juice of a suit
/// charger, at the spawn and at each refill.
#[test]
fn a_charger_holds_the_juice_the_map_gives_it() {
    for (class, key) in [
        ("func_healthcharger", "health"),
        ("func_recharge", "armorvalue"),
    ] {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        let ent = charger(&mut game, &mut eng, class, &[(key, "7.9")]);
        assert_eq!(game.state.chargers[&ent].juice, 7, "{class}");
        game.state.chargers.get_mut(&ent).expect("the row").juice = 0;
        recharge(&mut game.state, &mut eng, ent);
        assert_eq!(game.state.chargers[&ent].juice, 7, "{class}");
    }
}

/// A player with no room for one whole health, or with 100 armor, hears the deny sound and takes no
/// juice.
#[test]
fn a_full_player_is_denied_by_a_charger() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    let wall = charger(&mut game, &mut eng, "func_healthcharger", &[]);
    let suit = charger(&mut game, &mut eng, "func_recharge", &[]);
    let v = eng.ent_mut(1).expect("player 1");
    v.classname = "player".to_string();
    v.max_health = 100.0;
    v.health = 99.5;
    v.armorvalue = 100.0;
    eng.set_time(10.0);
    eng.sounds.clear();

    health_use(&mut game, &mut eng, wall, 1);
    suit_use(&mut game, &mut eng, suit, Some(1));

    assert_eq!(sounds_of(&eng, wall)[0].1, "items/medshotno1.wav");
    assert_eq!(sounds_of(&eng, suit)[0].1, "items/suitchargeno1.wav");
    assert_eq!(game.state.chargers[&wall].juice, 50);
    assert_eq!(game.state.chargers[&suit].juice, 30);
    assert_eq!(eng.ent(1).expect("player 1").health, 99.5);
}

/// The first armor of a suit charger is a kevlar vest. A vest with a helmet stays one. A spectator
/// gets nothing.
#[test]
fn a_suit_charger_gives_a_vest_to_a_player_without_one() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    let ent = charger(&mut game, &mut eng, "func_recharge", &[]);
    for e in [1, 2] {
        let v = eng.ent_mut(e).expect("a player");
        v.classname = "player".to_string();
        v.armorvalue = 0.0;
    }
    game.players.get_mut(&1).expect("player 1").kevlar = ArmorType::None;
    game.players.get_mut(&2).expect("player 2").kevlar = ArmorType::VestHelm;
    eng.set_time(10.0);
    suit_use(&mut game, &mut eng, ent, Some(1));
    eng.set_time(11.0);
    suit_use(&mut game, &mut eng, ent, Some(2));
    assert_eq!(game.players[&1].kevlar, ArmorType::Vest);
    assert_eq!(game.players[&2].kevlar, ArmorType::VestHelm);

    eng.set_time(12.0);
    eng.ent_mut(1).expect("player 1").flags |= crate::consts::FL_SPECTATOR;
    suit_use(&mut game, &mut eng, ent, Some(1));
    assert_eq!(eng.ent(1).expect("player 1").armorvalue, 1.0);
}
