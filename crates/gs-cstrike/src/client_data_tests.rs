//! What a client is sent of its own player: UpdateClientData through the game's surface.

use gs_hooks::surface::{EngineApi, GameDll};

use crate::double::Double;
use crate::player::signals::SIGNAL_BOMB;
use crate::player::{Player, OBS_CHASE_FREE, OBS_IN_EYE};
use crate::Game;

/// `PLAYER_CAN_SHOOT` and `PLAYER_IN_BOMB_ZONE`.
const CAN_SHOOT: i32 = 1 << 0;
const IN_BOMB_ZONE: i32 = 1 << 2;

/// A game with players 1 and 2. Player 2 has 70 health, 30 rounds of 9 mm and a physinfo of
/// its own, and may shoot.
fn two_players() -> (Game, Double) {
    let mut eng = Double::new(4);
    let mut game = Game::default();
    game.rules.freeze_period = false;
    for (ent, health) in [(1, 100.0), (2, 70.0)] {
        let v = eng.ent_mut(ent).expect("a client's edict");
        v.health = health;
        v.fov = f32::from(ent) * 10.0;
        v.origin = [f32::from(ent), 0.0, 0.0];
        eng.set_physics_key_value(ent, "slot", &ent.to_string());
    }
    let watched = Player {
        can_shoot: true,
        ammo_9mm: 30,
        ..Player::default()
    };
    game.players.insert(1, Player::default());
    game.players.insert(2, watched);
    (game, eng)
}

/// Player 1 watches player 2 in observer mode `mode`.
fn observe(game: &mut Game, eng: &mut Double, mode: i32) {
    let v = eng.ent_mut(1).expect("client 1");
    (v.iuser1, v.iuser2, v.iuser3) = (mode, 2, 7);
    let observer = game.players.get_mut(&1).expect("player 1");
    observer.observer_target = Some(2);
}

#[test]
fn a_first_person_spectator_is_sent_the_data_of_the_watched_player() {
    let (mut game, mut eng) = two_players();
    observe(&mut game, &mut eng, OBS_IN_EYE);

    let cd = game.client_data(&mut eng, 1, true);

    assert_eq!((cd.health, cd.fov, cd.origin[0]), (70.0, 20.0, 2.0));
    assert_eq!(cd.ammo_nails, 30);
    // The observer state, the target's iuser3 bits left out, and the physinfo are its own.
    assert_eq!((cd.iuser1, cd.iuser2, cd.iuser3), (OBS_IN_EYE, 2, 7));
    let physinfo = String::from_utf8_lossy(&cd.physinfo.0);
    assert!(physinfo.contains("\\slot\\1"), "{physinfo}");
}

#[test]
fn a_spectator_in_another_mode_is_sent_its_own_data() {
    let (mut game, mut eng) = two_players();
    observe(&mut game, &mut eng, OBS_CHASE_FREE);

    let cd = game.client_data(&mut eng, 1, true);

    assert_eq!((cd.health, cd.ammo_nails), (100.0, 0));
}

#[test]
fn a_health_below_zero_is_sent_as_zero() {
    let (mut game, mut eng) = two_players();
    eng.ent_mut(1).expect("client 1").health = -35.0;

    assert_eq!(game.client_data(&mut eng, 1, false).health, 0.0);
}

#[test]
fn a_player_in_a_bomb_zone_is_sent_the_bit() {
    let (mut game, mut eng) = two_players();
    let player = game.players.get_mut(&2).expect("player 2");
    player.signals.signal(SIGNAL_BOMB);
    player.signals.update();

    let cd = game.client_data(&mut eng, 2, true);

    assert_eq!(cd.iuser3, CAN_SHOOT | IN_BOMB_ZONE);
}

/// A plugin may set bits of its own in the edict's iuser3.
#[test]
fn the_edicts_own_iuser3_bits_are_sent_too() {
    let (mut game, mut eng) = two_players();
    eng.ent_mut(2).expect("client 2").iuser3 = 1 << 5;

    let cd = game.client_data(&mut eng, 2, true);

    assert_eq!(cd.iuser3, CAN_SHOOT | 1 << 5);
}

/// ClientPutInServer runs a whole Spawn before it makes the newcomer a spectator.
#[test]
fn a_newcomer_may_shoot_outside_the_freeze_period() {
    for (freeze, bit) in [(false, CAN_SHOOT), (true, 0)] {
        let mut eng = Double::new(4);
        let mut game = Game::default();
        game.rules.freeze_period = freeze;

        game.client_put_in_server(&mut eng, 1);

        let cd = game.client_data(&mut eng, 1, true);
        assert_eq!(cd.iuser3 & CAN_SHOOT, bit);
    }
}
