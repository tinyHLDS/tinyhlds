//! Tests of the HE grenade through the whole game loop: the throw, the bounce, and the fuse.

use gs_hooks::surface::{EngineApi, GameDll};

use crate::double::Double;
use crate::player::FL_ONGROUND as ON_GROUND;
use crate::Game;

const IN_ATTACK: i32 = 1 << 0;
/// SVC_TEMPENTITY, the message kind of a temporary entity.
const SVC_TEMPENTITY: u8 = 23;
/// TE_EXPLOSION, the temporary entity type. The explosion's first body byte.
const TE_EXPLOSION: u8 = 3;

fn entity(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) {
    for (k, v) in keys {
        game.key_value(eng, ent, k, v);
    }
    game.spawn(eng, ent);
}

/// Client 1 is a CT at the spawn point, as the shotgun tests have it.
fn spawn_ct(game: &mut Game, eng: &mut Double) {
    game.game_init(eng);
    game.server_activate(eng, 8);
    entity(game, eng, 0, &[("classname", "worldspawn")]);
    entity(
        game,
        eng,
        4,
        &[
            ("classname", "info_player_deathmatch"),
            ("origin", "1088 -1000 224"),
            ("angles", "0 90 0"),
        ],
    );
    game.client_put_in_server(eng, 1);
    game.player_pre_think(eng, 1);
    game.player_pre_think(eng, 1);
    assert!(game.client_command(eng, 1, "jointeam 5"));
    assert!(game.client_command(eng, 1, "joinclass 1"));
    game.player_pre_think(eng, 1);
    eng.sent.clear();
    eng.removed.clear();
}

/// An HE grenade in hand, standing on the ground at the origin, with the reserve of one.
fn hegrenade_in_hand(game: &mut Game, eng: &mut Double) -> u16 {
    spawn_ct(game, eng);
    let item = crate::weapons::inventory::give_named_item(
        &mut game.state,
        eng,
        &game.ids,
        &game.rules,
        &mut game.players,
        1,
        "weapon_hegrenade",
        &Default::default(),
    )
    .expect("the grenade is given");
    assert!(game.client_command(eng, 1, "weapon_hegrenade"));
    assert_eq!(game.players[&1].active, Some(item));
    game.rules.freeze_period = false;
    game.players.get_mut(&1).expect("client 1").next_attack = 0.0;
    game.players.get_mut(&1).expect("client 1").can_shoot = true;
    {
        let v = eng.ent_mut(1).expect("client 1");
        v.origin = [0.0; 3];
        v.view_ofs = [0.0, 0.0, 17.0];
        v.v_angle = [0.0; 3];
        v.punchangle = [0.0; 3];
        v.velocity = [0.0; 3];
        v.flags |= ON_GROUND;
    }
    item
}

/// One press and one release of IN_ATTACK, which pulls the pin.
fn pull_pin(game: &mut Game, eng: &mut Double) {
    eng.ent_mut(1).expect("client 1").button = IN_ATTACK;
    game.player_post_think(eng, 1);
    eng.ent_mut(1).expect("client 1").button = 0;
    game.player_post_think(eng, 1);
}

/// The idle after the pin: the 0.5 second timer runs down on the client under CLIENT_WEAPONS, where
/// WEAPON_TIME_BASE is 0, so the test ends it. Then the next post-think is the idle that throws.
fn throw_at_eleven(game: &mut Game, eng: &mut Double) {
    let item = game.players[&1].active.expect("the grenade is in hand");
    game.state
        .weapons
        .get_mut(item)
        .expect("the grenade")
        .time_weapon_idle = 0.0;
    eng.set_time(11.0);
    game.player_post_think(eng, 1);
}

/// The grenade entities in the world, which the throw made.
fn grenades(game: &Game) -> Vec<u16> {
    game.state.grenades.keys().copied().collect()
}

/// Pins CHEGrenade::PrimaryAttack and WeaponIdle. The pin is pulled at once, and the throw is made
/// by the next idle once the 0.5 second timer ends. The grenade leaves the player's hand as the one
/// entity, owned by the player.
#[test]
fn a_pulled_pin_throws_one_grenade_owned_by_the_player() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    eng.set_time(10.0);
    hegrenade_in_hand(&mut game, &mut eng);

    pull_pin(&mut game, &mut eng);
    assert!(
        grenades(&game).is_empty(),
        "the pin is pulled before any throw"
    );

    throw_at_eleven(&mut game, &mut eng);

    let made = grenades(&game);
    assert_eq!(made.len(), 1, "one grenade is thrown");
    let grenade = eng.ent(made[0]).expect("the grenade");
    assert_eq!(grenade.owner, Some(1), "the player owns the grenade");
}

/// A throw of the original server: the speed of the throw and the running player's velocity are
/// rounded once, in the sum.
#[test]
fn a_throw_on_the_run_is_rounded_once() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    eng.set_time(10.0);
    hegrenade_in_hand(&mut game, &mut eng);
    pull_pin(&mut game, &mut eng);
    let v = eng.ent_mut(1).expect("client 1");
    v.v_angle = [0xbfe1_e697, 0x42bd_1bcc, 0].map(f32::from_bits);
    v.velocity = [0x41c4_3c41, 0x434e_4ef6, 0].map(f32::from_bits);

    throw_at_eleven(&mut game, &mut eng);

    assert_eq!(
        eng.ent(grenades(&game)[0]).expect("the grenade").velocity,
        [-22.877_138, 801.455_5, 122.213_844]
    );
}

/// The pitch of a throw can lie 4e-17 above the middle between two floats, where a double rounds it
/// down. The angle, and the speed up, are of a bot's throw on the original server (de_inferno).
#[test]
fn a_throw_next_to_a_halfway_case_rounds_like_the_x87() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    eng.set_time(10.0);
    hegrenade_in_hand(&mut game, &mut eng);
    pull_pin(&mut game, &mut eng);
    eng.ent_mut(1).expect("client 1").v_angle = [f32::from_bits(0xbf61_57ff), 0.0, 0.0];
    throw_at_eleven(&mut game, &mut eng);
    let grenade = eng.ent(grenades(&game)[0]).expect("the grenade");
    assert_eq!(grenade.velocity[2].to_bits(), 0x42e2_40bf);
}

/// Pins CGrenade::BounceTouch. In the air, a touch of the world plays he_bounce-1.wav (the damage
/// is over 50, so BounceSound takes no random draw) and does not damp the velocity. On the ground,
/// the velocity is scaled by 0.8.
#[test]
fn a_bounce_plays_the_bounce_sound_and_damps_only_on_the_ground() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    eng.set_time(10.0);
    hegrenade_in_hand(&mut game, &mut eng);
    pull_pin(&mut game, &mut eng);
    throw_at_eleven(&mut game, &mut eng);
    let ent = grenades(&game)[0];

    eng.sounds.clear();
    eng.ent_mut(ent).expect("the grenade").velocity = [100.0, 0.0, 0.0];
    game.touch(&mut eng, ent, 0);
    assert!(
        eng.sounds.iter().any(|s| s.2 == "weapons/he_bounce-1.wav"),
        "the bounce sound plays"
    );
    assert_eq!(
        eng.ent(ent).expect("the grenade").velocity,
        [100.0, 0.0, 0.0]
    );

    eng.ent_mut(ent).expect("the grenade").flags |= ON_GROUND;
    game.touch(&mut eng, ent, 0);
    let v = eng.ent(ent).expect("the grenade").velocity;
    assert!(
        (v[0] - 80.0).abs() < 1e-3,
        "on the ground the velocity is damped to 0.8"
    );
}

/// Pins CGrenade::TumbleThink, and Detonate3. The fuse ends once the time is past the 1.5 seconds
/// from the throw (dmgtime, ShootTimed2); the next think detonates. The explosion is a
/// TE_EXPLOSION, and the grenade is removed after the smoke (Smoke3_C).
#[test]
fn a_fuse_of_one_and_a_half_seconds_explodes_on_the_next_think() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    eng.set_time(10.0);
    hegrenade_in_hand(&mut game, &mut eng);
    pull_pin(&mut game, &mut eng);
    throw_at_eleven(&mut game, &mut eng);
    let ent = grenades(&game)[0];
    eng.sent.clear();

    let mut exploded_at = None;
    let mut t = 11.0_f32;
    while t < 14.0 {
        t += 0.1;
        eng.set_time(t);
        if !game.state.grenades.contains_key(&ent) {
            break;
        }
        let due = eng.ent(ent).is_some_and(|v| v.nextthink <= t);
        if due {
            game.think(&mut eng, ent);
        }
        let blew = eng
            .sent
            .iter()
            .any(|(_, kind, body)| *kind == SVC_TEMPENTITY && body.first() == Some(&TE_EXPLOSION));
        if blew && exploded_at.is_none() {
            exploded_at = Some(t);
        }
    }

    let at = exploded_at.expect("the grenade explodes");
    assert!(
        (at - 12.5).abs() < 0.15,
        "the explosion comes on the first think after the fuse, got {at}"
    );
    assert!(
        eng.marked_for_removal(ent),
        "the grenade is marked for removal after the smoke"
    );
}

/// Pins CGrenade::Explode3. The first fireball is a TE_EXPLOSION 20 units above the grenade, at
/// scale 25 and framerate 30 with no flags.
#[test]
fn the_explosion_sends_the_first_fireball_above_the_grenade() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    eng.set_time(10.0);
    hegrenade_in_hand(&mut game, &mut eng);
    pull_pin(&mut game, &mut eng);
    throw_at_eleven(&mut game, &mut eng);
    let ent = grenades(&game)[0];
    {
        let v = eng.ent_mut(ent).expect("the grenade");
        v.origin = [64.0, 0.0, 0.0];
        v.velocity = [0.0; 3];
    }
    eng.sent.clear();

    let mut t = 11.0_f32;
    while t < 13.0 && game.state.grenades.contains_key(&ent) {
        t += 0.1;
        eng.set_time(t);
        if eng.ent(ent).is_some_and(|v| v.nextthink <= t) {
            game.think(&mut eng, ent);
        }
        if eng
            .sent
            .iter()
            .any(|(_, kind, body)| *kind == SVC_TEMPENTITY && body.first() == Some(&TE_EXPLOSION))
        {
            break;
        }
    }

    let body = eng
        .sent
        .iter()
        .find(|(_, kind, body)| *kind == SVC_TEMPENTITY && body.first() == Some(&TE_EXPLOSION))
        .map(|(_, _, body)| body.clone())
        .expect("the grenade explodes");
    let coord = |at: usize| f32::from(i16::from_le_bytes([body[at], body[at + 1]])) / 8.0;
    assert_eq!(
        [coord(1), coord(3), coord(5)],
        [64.0, 0.0, 20.0],
        "the first fireball is 20 units above the grenade"
    );
    assert_eq!(&body[9..], &[25, 30, 0], "scale 25, framerate 30, no flags");
}

/// Pins the grenade switch of CBasePlayer::Killed. A player who dies with the HE in hand and the
/// attack held throws it from his eyes. The original passes pev->angles as the velocity and takes
/// no ammo. With the attack up, nothing is thrown.
#[test]
fn a_player_dying_with_the_attack_held_throws_his_grenade() {
    for held in [false, true] {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        eng.set_time(10.0);
        let item = hegrenade_in_hand(&mut game, &mut eng);
        let index = usize::try_from(game.state.weapons.get(item).expect("the HE").primary_ammo)
            .expect("an ammo index");
        let ammo = game.players[&1].ammo[index];
        {
            let v = eng.ent_mut(1).expect("client 1");
            v.angles = [0.0, 30.0, 0.0];
            v.button = if held { IN_ATTACK } else { 0 };
            v.health = 0.0;
        }
        let mut actors = crate::actors::Actors {
            players: &mut game.players,
            rules: &mut game.rules,
            ids: &game.ids,
            hooks: &gs_hooks::CombatHooks::default(),
        };
        crate::combat::killed::killed(
            &mut game.state,
            &mut actors,
            &mut eng,
            1,
            Some(0),
            0,
            crate::combat::killed::Gib::Normal,
        );
        let made = grenades(&game);
        if !held {
            assert!(made.is_empty(), "nothing is thrown with the attack up");
            continue;
        }
        assert_eq!(made.len(), 1, "the grenade is thrown");
        let g = eng.ent(made[0]).expect("the grenade");
        assert_eq!(g.owner, Some(1));
        assert_eq!(g.origin, [0.0, 0.0, 17.0]);
        assert_eq!(g.velocity, [0.0, 30.0, 0.0]);
        // the game fixes take the thrown one.
        assert_eq!(
            game.players[&1].ammo[index],
            ammo - 1,
            "the thrown grenade is spent"
        );
    }
}
