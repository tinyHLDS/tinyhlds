//! Tests of the flashbang and the smoke grenade through the game loop: the throw, the flash on a
//! player, and the smoke cloud's detonation.

use gs_hooks::surface::{EngineApi, GameDll};

use crate::double::Double;
use crate::grenade::GrenadeThink;
use crate::player::usermsg::Msg;
use crate::player::FL_ONGROUND as ON_GROUND;
use crate::weapons::WeaponId;
use crate::Game;

const IN_ATTACK: i32 = 1 << 0;

fn entity(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) {
    for (k, v) in keys {
        game.key_value(eng, ent, k, v);
    }
    game.spawn(eng, ent);
}

/// Client 1 is a CT at the spawn point, as the HE grenade tests have it.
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

/// A grenade of `weapon` in hand, standing on the ground at the origin with its reserve of one.
/// The player's body is a 32 by 72 box, so the flash can find it (the view is 17 up).
fn grenade_in_hand(game: &mut Game, eng: &mut Double, weapon: &str) -> u16 {
    spawn_ct(game, eng);
    let item = crate::weapons::inventory::give_named_item(
        &mut game.state,
        eng,
        &game.ids,
        &game.rules,
        &mut game.players,
        1,
        weapon,
        &Default::default(),
    )
    .expect("the grenade is given");
    assert!(game.client_command(eng, 1, weapon));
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
        // A player is a "player" that can take damage (DAMAGE_YES).
        v.classname = "player".to_string();
        v.takedamage = crate::consts::DAMAGE_YES;
        v.absmin = [-16.0, -16.0, -36.0];
        v.absmax = [16.0, 16.0, 36.0];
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

/// The idle after the pin ends its 0.5 second timer, then the next idle throws the grenade.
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

/// A FixedUnsigned16 at scale 4096, as the ScreenFade's times are sent: the product is truncated to
/// an int and clamped to the short's range.
fn fixed(value: f32) -> [u8; 2] {
    let scaled = (value * 4096.0) as i32;
    (scaled.clamp(0, 65535) as u16).to_le_bytes()
}

/// The ScreenFade body RadiusFlash's PlayerBlind sends: the duration and the hold as
/// FixedUnsigned16, the flags (0), the color (255, 255, 255) and the alpha.
fn screen_fade(duration: f32, hold: f32, alpha: u8) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend(fixed(duration));
    body.extend(fixed(hold));
    body.extend([0u8, 0u8]);
    body.extend([255u8, 255, 255, alpha]);
    body
}

/// Throws a flashbang, then puts it 100 units in front of client 1 and detonates it. The player
/// stands at the origin with its view yawed `yaw` degrees. Returns the ScreenFade the client
/// received, the player's blind alpha, and the eye height RadiusFlash aimed at.
fn flash_100_units_away(game: &mut Game, eng: &mut Double, yaw: f32) -> (Vec<u8>, u8, f32) {
    eng.set_time(10.0);
    grenade_in_hand(game, eng, "weapon_flashbang");
    pull_pin(game, eng);
    throw_at_eleven(game, eng);
    let ent = grenades(game)[0];
    {
        let v = eng.ent_mut(ent).expect("the flashbang");
        v.origin = [100.0, 0.0, 0.0];
        v.velocity = [0.0; 3];
    }
    eng.ent_mut(1).expect("client 1").v_angle = [0.0, yaw, 0.0];
    game.state
        .grenades
        .get_mut(&ent)
        .expect("the flashbang")
        .think = GrenadeThink::Detonate;
    eng.sent.clear();

    // The game fixes aim at EyePosition, the origin plus view_ofs.
    let eye = eng.ent(1).expect("client 1").view_ofs[2];
    game.think(eng, ent);

    let screen_fade_kind = game.ids.get(Msg::ScreenFade);
    let body = eng
        .sent
        .iter()
        .find(|(_, kind, _)| *kind == screen_fade_kind)
        .map(|(_, _, body)| body.clone())
        .expect("the player is sent a ScreenFade");
    let alpha = game.players[&1].blind_alpha;
    (body, alpha as u8, eye)
}

/// The adjusted damage of RadiusFlash for the flash at (100, 0, 1) and the eyes at (0, 0, eye): 4
/// less the distance times 4 / 1500, floored at zero.
fn adjusted_damage(eye: f32) -> f32 {
    let dz = 1.0_f32 - eye;
    let distance = (100.0_f32 * 100.0 + dz * dz).sqrt();
    (4.0_f32 - distance * (4.0_f32 / 1500.0)).max(0.0)
}

/// Pins RadiusFlash, for a player who faces the flash: the dot product of the flash's line from the
/// eyes and the view is not negative, so the alpha is 255 and the fade is the adjusted damage times
/// 3 and the hold that over 1.5. PlayerBlind sends those as they are, and the color is white.
#[test]
fn a_flash_100_units_in_front_of_a_player_fades_the_screen_to_white() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    let (body, alpha, eye) = flash_100_units_away(&mut game, &mut eng, 0.0);

    let adjusted = adjusted_damage(eye);
    let expected = screen_fade(adjusted * 3.0, (f64::from(adjusted) / 1.5) as f32, 255);
    assert_eq!(body, expected);
    assert_eq!(alpha, 255);
}

/// Pins RadiusFlash, for a player looking away from the flash: the dot product is negative, so the
/// alpha is 200, and the fade is the adjusted damage times 1.75 and the hold that over 3.5. The
/// screen fades weaker than when the flash is in view.
#[test]
fn a_flash_behind_a_player_fades_the_screen_less() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    let (body, alpha, eye) = flash_100_units_away(&mut game, &mut eng, 180.0);

    let adjusted = adjusted_damage(eye);
    let expected = screen_fade(
        (f64::from(adjusted) * 1.75) as f32,
        (f64::from(adjusted) / 3.5) as f32,
        200,
    );
    assert_eq!(body, expected);
    assert_eq!(alpha, 200);
}

/// PlayerBlind sends the flashed player's fade to each player that watches it in-eye, unless
/// mp_fadetoblack is FADETOBLACK_STAY.
#[test]
fn a_flash_fades_the_screen_of_the_in_eye_spectator_too() {
    for (fadetoblack, want) in [(0.0, 1), (1.0, 0)] {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        eng.set_time(10.0);
        grenade_in_hand(&mut game, &mut eng, "weapon_flashbang");
        eng.cvar_set_float(
            gs_hooks::surface::CvarRef::Name("mp_fadetoblack"),
            fadetoblack,
        );
        game.client_put_in_server(&mut eng, 2);
        {
            let v = eng.ent_mut(2).expect("client 2");
            v.origin = [5000.0; 3];
            v.iuser1 = crate::player::OBS_IN_EYE;
            v.iuser2 = 1;
        }
        pull_pin(&mut game, &mut eng);
        throw_at_eleven(&mut game, &mut eng);
        let ent = grenades(&game)[0];
        {
            let v = eng.ent_mut(ent).expect("the flashbang");
            v.origin = [100.0, 0.0, 0.0];
            v.velocity = [0.0; 3];
        }
        game.state
            .grenades
            .get_mut(&ent)
            .expect("the flashbang")
            .think = GrenadeThink::Detonate;
        eng.sent.clear();
        game.think(&mut eng, ent);

        let kind = game.ids.get(Msg::ScreenFade);
        let fades = |to: u16| {
            eng.sent
                .iter()
                .filter(|(dest, k, _)| *k == kind && *dest == gs_hooks::surface::MsgDest::One(to))
                .count()
        };
        assert_eq!(
            (fades(1), fades(2)),
            (1, want),
            "mp_fadetoblack {fadetoblack}"
        );
    }
}

/// Pins ShootSmokeGrenade: the thrown smoke grenade has the smoke's think (SG_TumbleThink), 35
/// damage, and the gravity and friction of a thrown flashbang. Its event is the smoke's first
/// precached event (m_usCreateSmoke).
#[test]
fn a_smoke_grenade_thrown_carries_the_smoke_event_and_its_tumble() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    eng.set_time(10.0);
    grenade_in_hand(&mut game, &mut eng, "weapon_smokegrenade");
    pull_pin(&mut game, &mut eng);
    throw_at_eleven(&mut game, &mut eng);

    let ent = grenades(&game)[0];
    let grenade = game.state.grenades[&ent];
    assert_eq!(grenade.think, GrenadeThink::SgTumble);
    let event = game.state.weapon_precache[WeaponId::SmokeGrenade as usize].events[0];
    assert_eq!(grenade.usevent, event);
    let v = eng.ent(ent).expect("the smoke grenade");
    assert_eq!(v.dmg, 35.0, "the smoke grenade's damage");
    assert_eq!(v.gravity, 0.5, "gravity");
    assert_eq!(v.friction, 0.8, "friction");
    assert_eq!(v.owner, Some(1));
}

/// Pins SG_TumbleThink, and SG_Detonate. On the ground and past its fuse, the grenade is set to
/// detonate. The detonation plays the smoke event at its place, with light smoke off, since no
/// other grenade is near (the grenade itself is at distance 0 and is skipped). The grenade is then
/// flung up with a random velocity, x and y RANDOM_FLOAT(-175, 175) and z RANDOM_FLOAT(250, 350),
/// and its first puff is due in a tenth of a second.
#[test]
fn a_smoke_grenade_on_the_ground_past_its_fuse_detonates_into_its_cloud() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    eng.set_time(10.0);
    grenade_in_hand(&mut game, &mut eng, "weapon_smokegrenade");
    pull_pin(&mut game, &mut eng);
    throw_at_eleven(&mut game, &mut eng);
    let ent = grenades(&game)[0];
    let usevent = game.state.grenades[&ent].usevent;
    {
        let v = eng.ent_mut(ent).expect("the smoke grenade");
        v.origin = [32.0, -16.0, 8.0];
        v.velocity = [0.0; 3];
        v.flags |= ON_GROUND;
    }
    eng.set_time(13.0);
    eng.events.clear();
    eng.sounds.clear();

    game.think(&mut eng, ent);
    assert_eq!(
        game.state.grenades[&ent].think,
        GrenadeThink::SgDetonate,
        "the fuse is out and the grenade is on the ground"
    );
    assert!(eng.events.is_empty(), "the cloud waits for the next think");

    // The detonation's three draws are the velocity, in the order x, y, z, and nothing else draws
    // before them.
    let mut stream = eng.random.clone();
    let expected_velocity = [
        stream.random_float(-175.0, 175.0),
        stream.random_float(-175.0, 175.0),
        stream.random_float(250.0, 350.0),
    ]
    .map(|c| c as f32);
    game.think(&mut eng, ent);

    assert!(
        eng.sounds.iter().any(|s| s.2 == "weapons/sg_explode.wav"),
        "the detonation plays weapons/sg_explode.wav"
    );
    assert_eq!(eng.events.len(), 1, "the cloud's event is played once");
    let (flags, invoker, index, _, args) = &eng.events[0];
    assert_eq!(*flags, 2, "FEV_RELIABLE");
    assert_eq!(*invoker, None);
    assert_eq!(*index, usevent);
    assert_eq!(
        args.origin,
        [32.0, -16.0, 8.0],
        "the cloud is where it was detonated"
    );
    assert_eq!(args.angles, [0.0; 3], "the event's angles are g_vecZero");
    assert_eq!((args.iparam2, args.bparam1, args.bparam2), (1, 0, 0));

    assert_eq!(
        eng.ent(ent).expect("the grenade").velocity,
        expected_velocity
    );
    let grenade = game.state.grenades[&ent];
    assert_eq!(grenade.think, GrenadeThink::SgSmoke);
    let next = eng.ent(ent).expect("the grenade").nextthink;
    assert!(
        (next - 13.1).abs() < 1e-4,
        "the next puff is due in a tenth of a second, got {next}"
    );
}

/// A flashbang with under a tenth of a second on its fuse does not fly.
#[test]
fn a_flashbang_without_time_stays_where_it_is() {
    let mut state = crate::entity::GameState::default();
    let mut eng = Double::new(32);
    eng.set_time(10.0);
    let mut thrown = |time| {
        let ent = crate::grenade::shoot_timed(
            &mut state,
            &mut eng,
            1,
            [0.0; 3],
            [100.0; 3],
            time,
            &Default::default(),
        )
        .expect("a grenade");
        let v = eng.ent(ent).expect("a grenade");
        (v.velocity, v.nextthink)
    };
    assert_eq!(thrown(0.05), ([0.0; 3], 10.0));
    assert_eq!(thrown(1.5), ([100.0; 3], 10.1));
}
