//! Tests of the m3 and the xm1014 through the whole game loop, as the pistol tests are.

use gs_hooks::surface::{EngineApi, GameDll};

use super::WeaponId;
use crate::double::{Double, TraceBlock};
use crate::player::FL_ONGROUND as ON_GROUND;
use crate::Game;

const IN_ATTACK: i32 = 1 << 0;
const IN_RELOAD: i32 = 1 << 13;
/// FEV_NOTHOST.
const FEV_NOTHOST: i32 = 1;

fn entity(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) {
    for (k, v) in keys {
        game.key_value(eng, ent, k, v);
    }
    game.spawn(eng, ent);
}

/// Client 1 is a CT at the spawn point, as the pistol tests have it.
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

/// A shotgun in hand, standing on the ground at the origin, looking down +x, with the reserve
/// of 10 shells. The breakable of the tests is entity 9.
fn shotgun_in_hand(game: &mut Game, eng: &mut Double, class: &str, id: WeaponId) -> u16 {
    spawn_ct(game, eng);
    let item = crate::weapons::inventory::give_named_item(
        &mut game.state,
        eng,
        &game.ids,
        &game.rules,
        &mut game.players,
        1,
        class,
        &Default::default(),
    )
    .expect("the shotgun is given");
    assert!(game.client_command(eng, 1, class));
    assert_eq!(game.players[&1].active, Some(item));
    assert_eq!(game.state.weapons.get(item).expect("the gun").id, id);
    game.players.get_mut(&1).expect("client 1").next_attack = 0.0;
    game.players.get_mut(&1).expect("client 1").can_shoot = true;
    game.rules.freeze_period = false;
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

/// A breakable with 1000 health, so that nine pellets of 16 leave it standing.
fn breakable(game: &mut Game, eng: &mut Double, ent: u16) {
    entity(
        game,
        eng,
        ent,
        &[("classname", "func_breakable"), ("material", "1")],
    );
    eng.ent_mut(ent).expect("the breakable").health = 1000.0;
}

/// Every trace hits the breakable at `fraction` of its length.
fn every_pellet_hits_the_breakable_at(eng: &mut Double, fraction: f32) {
    eng.trace_blocks = vec![TraceBlock {
        end: None,
        hit: 9,
        fraction,
        hitgroup: 0,
        normal: [-1.0, 0.0, 0.0],
        texture: None,
    }];
}

/// One press and one release of IN_ATTACK.
fn press_attack(game: &mut Game, eng: &mut Double) {
    eng.ent_mut(1).expect("client 1").button = IN_ATTACK;
    game.player_post_think(eng, 1);
    eng.ent_mut(1).expect("client 1").button = 0;
    game.player_post_think(eng, 1);
}

/// Pins CM3::PrimaryAttack, through one round of the game loop. Nine pellets (FireBullets(9,...))
/// each reach the breakable at 500 of 3000 units, which is fraction 1/6, so each does int((1 - 1/6) *
/// 20) = 16. The pellets are summed in the multi-damage and applied once: 1000 - 144 = 856. The
/// timers are 0.875 for the next attack and 2.5 for the idle, the event is FEV_NOTHOST with zero
/// arguments, and the punch is -4 to -6 on the ground.
#[test]
fn an_m3_round_fires_nine_pellets_and_applies_their_sum_once() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    let item = shotgun_in_hand(&mut game, &mut eng, "weapon_m3", WeaponId::M3);
    breakable(&mut game, &mut eng, 9);
    every_pellet_hits_the_breakable_at(&mut eng, 1.0 / 6.0);
    let before = game.state.weapons.get(item).expect("the m3").clip;

    press_attack(&mut game, &mut eng);

    let w = game.state.weapons.get(item).expect("the m3");
    assert_eq!(w.clip, before - 1, "one round is used");
    assert_eq!(eng.ent(9).expect("the breakable").health, 1000.0 - 144.0);
    assert!(
        (w.next_primary_attack - 0.875).abs() < 1e-6,
        "{}",
        w.next_primary_attack
    );
    assert!(
        (w.time_weapon_idle - 2.5).abs() < 1e-6,
        "{}",
        w.time_weapon_idle
    );
    assert_eq!(w.in_special_reload, 0);
    let punch = eng.ent(1).expect("client 1").punchangle[0];
    assert!((-6.0..=-4.0).contains(&punch), "{punch}");
    let (flags, _, index, delay, args) = eng.events[eng.events.len() - 1];
    assert_eq!(flags, FEV_NOTHOST);
    assert_eq!(
        index,
        game.state.weapon_precache[WeaponId::M3 as usize].events[0]
    );
    assert_eq!(delay, 0.0);
    assert_eq!((args.iparam1, args.iparam2, args.bparam1), (0, 0, 0));
}

/// Pins CXM1014::PrimaryAttack, through one round of the game loop. Six pellets at 500 of 3048
/// units do int((1 - 500/3048) * 20) = 16 each, and the sum of 96 is applied once: 1000 - 96 =
/// 904. The timers are 0.25 for the next attack and 2.25 for the idle. The event carries iparam1 7
///      and the empty-clip flag, with zero floats since m_vVecAiming is zero. The punch is -3 to -5
///      on the ground.
#[test]
fn an_xm1014_round_fires_six_pellets_and_sets_its_own_timers() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    let item = shotgun_in_hand(&mut game, &mut eng, "weapon_xm1014", WeaponId::Xm1014);
    breakable(&mut game, &mut eng, 9);
    every_pellet_hits_the_breakable_at(&mut eng, 500.0 / 3048.0);
    let before = game.state.weapons.get(item).expect("the xm1014").clip;

    press_attack(&mut game, &mut eng);

    let w = game.state.weapons.get(item).expect("the xm1014");
    assert_eq!(w.clip, before - 1);
    assert_eq!(eng.ent(9).expect("the breakable").health, 1000.0 - 96.0);
    assert!(
        (w.next_primary_attack - 0.25).abs() < 1e-6,
        "{}",
        w.next_primary_attack
    );
    assert!(
        (w.time_weapon_idle - 2.25).abs() < 1e-6,
        "{}",
        w.time_weapon_idle
    );
    let punch = eng.ent(1).expect("client 1").punchangle[0];
    assert!((-5.0..=-3.0).contains(&punch), "{punch}");
    let (flags, _, index, _, args) = eng.events[eng.events.len() - 1];
    assert_eq!(flags, FEV_NOTHOST);
    assert_eq!(
        index,
        game.state.weapon_precache[WeaponId::Xm1014 as usize].events[0]
    );
    assert_eq!((args.fparam1, args.fparam2), (0.0, 0.0));
    assert_eq!(args.iparam1, 7);
    assert_eq!(args.bparam1, 0, "the clip is not empty");
}

/// Pins DefaultShotgunReload, through the m3 Reload. The start takes the start animation and
/// in_special_reload 1. The next idle tick that finds the timer up sets in_special_reload 2, and
/// the tick after loads one round from the reserve into the clip, leaving in_special_reload 1. The
/// m3 has no reload sounds, so none plays.
#[test]
fn an_m3_special_reload_loads_one_shell_per_idle_tick() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    let item = shotgun_in_hand(&mut game, &mut eng, "weapon_m3", WeaponId::M3);
    {
        let w = game.state.weapons.get_mut(item).expect("the m3");
        w.clip = 6;
        w.next_primary_attack = -1.0;
    }
    let slot = game.state.weapons.get(item).expect("m3").primary_ammo as usize;
    game.players.get_mut(&1).expect("client 1").ammo[slot] = 10;
    let reserve = 10;
    let sounds_before = eng.sounds.len();
    assert!(reserve > 0, "the reserve is {reserve}");

    eng.ent_mut(1).expect("client 1").button = IN_RELOAD;
    game.player_post_think(&mut eng, 1);
    eng.ent_mut(1).expect("client 1").button = 0;
    game.player_post_think(&mut eng, 1);
    let w = game.state.weapons.get(item).expect("the m3");
    assert_eq!(w.in_special_reload, 1, "the reload has started");
    assert_eq!(w.clip, 6);

    let mut ticks = 0;
    while game.state.weapons.get(item).expect("the m3").clip < 8 && ticks < 10 {
        game.state
            .weapons
            .get_mut(item)
            .expect("the m3")
            .time_weapon_idle = -1.0;
        game.state
            .weapons
            .get_mut(item)
            .expect("the m3")
            .next_primary_attack = -1.0;
        game.players.get_mut(&1).expect("client 1").next_attack = -1.0;
        game.player_post_think(&mut eng, 1);
        ticks += 1;
    }
    assert_eq!(
        game.state.weapons.get(item).expect("the m3").clip,
        8,
        "the clip is full"
    );
    assert_eq!(
        eng.sounds.len(),
        sounds_before,
        "the m3 plays no reload sound"
    );
    let left = game.players[&1].ammo[slot];
    assert_eq!(left, reserve - 2, "two shells came from the reserve");
}

/// The circular spread of FireBullets stays inside the unit disc.
#[test]
fn the_pellet_spread_stays_inside_the_unit_circle() {
    let mut eng = Double::new(32);
    for _ in 0..200 {
        let (x, y) = crate::combat::buckshot::circular_spread(&mut eng);
        assert!(f64::from(x) * f64::from(x) + y * y <= 1.0, "{x} {y}");
    }
}

/// Pins the original empty-clip order of CM3::PrimaryAttack (the `#else` of BUILD_LATEST_FIXES):
/// Reload runs first and starts the shell reload, then the clip is still 0, so the m3's
/// PlayEmptySound clicks once and clears the flag, and GetNextAttackDelay(1) replaces the reload's
/// 0.55 start delay.
#[test]
fn an_empty_m3_starts_its_reload_then_clicks_once_and_waits_one_second() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    let item = shotgun_in_hand(&mut game, &mut eng, "weapon_m3", WeaponId::M3);
    let slot = {
        let w = game.state.weapons.get_mut(item).expect("the m3");
        w.clip = 0;
        w.next_primary_attack = -1.0;
        w.play_empty_sound = true;
        w.primary_ammo as usize
    };
    game.players.get_mut(&1).expect("client 1").ammo[slot] = 10;
    eng.sounds.clear();

    eng.ent_mut(1).expect("client 1").button = IN_ATTACK;
    game.player_post_think(&mut eng, 1);

    let w = game.state.weapons.get(item).expect("the m3");
    assert_eq!(w.in_special_reload, 1, "the shell reload has started");
    assert_eq!(w.clip, 0, "no shell is in yet");
    assert!(
        !w.play_empty_sound,
        "the m3 clears the flag after the click"
    );
    assert_eq!(w.next_primary_attack, 1.0, "GetNextAttackDelay(1) wins");
    let clicks: Vec<_> = eng
        .sounds
        .iter()
        .filter(|s| s.2 == "weapons/dryfire_rifle.wav")
        .collect();
    assert_eq!(clicks.len(), 1, "one dry-fire click: {:?}", eng.sounds);
}

/// GetMaxSpeed of the m3 and the xm1014: M3_MAX_SPEED 230 and XM1014_MAX_SPEED 240, through the
/// player's max speed after the switch.
#[test]
fn the_shotguns_set_their_own_max_speed() {
    for (class, id, speed) in [
        ("weapon_m3", WeaponId::M3, 230.0),
        ("weapon_xm1014", WeaponId::Xm1014, 240.0),
    ] {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = shotgun_in_hand(&mut game, &mut eng, class, id);
        assert_eq!(super::base::max_speed(&game.state, item), speed, "{class}");
    }
}

/// Fires one round of `class` at time 10 and walks the frames to its shell. The player's
/// m_flEjectBrass is the fire time plus `delay` in float. A frame before it nothing is thrown; on
/// it ItemPostFrame clears it and EjectBrassLate sends Brass to the PVS. The view is level (forward
/// +x, right -y, up +z) and the player still, so the velocity is (25, -right draw, up draw) from
/// the engine's next two draws, and the origin is the weapon's plus view_ofs, -9 up and 16 forward.
/// The left vector is right * -9. The layout is the CS one.
fn the_shell_of(class: &str, id: WeaponId, delay: f32, sound: u8) {
    use crate::player::Msg;
    let mut game = Game::default();
    let mut eng = Double::new(32);
    let item = shotgun_in_hand(&mut game, &mut eng, class, id);
    // The deploy's wait is over (the scout and the AWP wait 1.25 seconds).
    game.state
        .weapons
        .get_mut(item)
        .expect("the weapon")
        .next_primary_attack = 0.0;
    eng.set_time(10.0);
    press_attack(&mut game, &mut eng);
    let due = 10.0f32 + delay;
    assert_eq!(game.players[&1].eject_brass, due, "{class}");

    // The punch of the shot is put back, and the weapon entity is placed and turned.
    eng.ent_mut(1).expect("client 1").punchangle = [0.0; 3];
    {
        let v = eng.ent_mut(item).expect("the weapon");
        v.origin = [100.0, 200.0, 300.0];
        v.angles = [0.0, 90.0, 0.0];
    }
    let brass = game.ids.get(Msg::Brass);
    eng.sent.clear();
    eng.set_time(due - 0.01);
    game.player_post_think(&mut eng, 1);
    assert!(eng.sent.iter().all(|m| m.1 != brass), "{class}: early");
    assert_eq!(game.players[&1].eject_brass, due);

    eng.set_time(due);
    let mut draws = eng.random.clone();
    let up = draws.random_float(100.0, 150.0) as f32;
    let right = draws.random_float(50.0, 70.0) as f32;
    game.player_post_think(&mut eng, 1);
    assert_eq!(game.players[&1].eject_brass, 0.0, "{class}: cleared");
    let sent: Vec<_> = eng.sent.iter().filter(|m| m.1 == brass).collect();
    assert_eq!(sent.len(), 1, "{class}");
    let c = |f: f32| ((f * 8.0) as i32 as i16).to_le_bytes();
    let mut want = vec![106u8]; // TE_MODEL
    for f in [116.0, 200.0, 308.0, 0.0, 9.0, 0.0, 25.0, -right, up] {
        want.extend_from_slice(&c(f));
    }
    want.push(64); // 90 degrees
    want.extend_from_slice(&game.state.weapon_precache[id as usize].shell.to_le_bytes());
    want.extend_from_slice(&[sound, 25, 1]);
    assert_eq!(sent[0].2, want, "{class}");
    assert!(
        matches!(sent[0].0, gs_hooks::surface::MsgDest::Pvs(o) if o == [116.0, 200.0, 308.0]),
        "{class}"
    );
    // The two draws are the shell's own: the stream is where the copy left it.
    assert_eq!(
        eng.random.random_float(0.0, 1.0),
        draws.random_float(0.0, 1.0)
    );
}

/// Pins the scout's, the AWP's and the M3's late shell: 0.56, 0.55 and 0.45 seconds after the
/// shot, TE_BOUNCE_SHELL for the rifles and TE_BOUNCE_SHOTSHELL for the M3.
#[test]
fn a_scout_awp_or_m3_shot_throws_its_shell_late() {
    the_shell_of("weapon_scout", WeaponId::Scout, 0.56, 1);
    the_shell_of("weapon_awp", WeaponId::Awp, 0.55, 1);
    the_shell_of("weapon_m3", WeaponId::M3, 0.45, 2);
}

/// Pins CBasePlayer::SetSuitUpdate, on the last round with no reserve: the body is empty, so the
/// shot sends the same messages and makes the same engine draws as a last round with a reserve.
#[test]
fn the_last_round_with_no_reserve_queues_no_suit_sentence() {
    let run = |reserve: bool| {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = shotgun_in_hand(&mut game, &mut eng, "weapon_m3", WeaponId::M3);
        let index = game.state.weapons.get(item).expect("the m3").primary_ammo as usize;
        game.state.weapons.get_mut(item).expect("the m3").clip = 1;
        game.players.get_mut(&1).expect("client 1").ammo[index] = i32::from(reserve);
        eng.set_time(10.0);
        eng.sent.clear();
        press_attack(&mut game, &mut eng);
        assert_eq!(game.state.weapons.get(item).expect("the m3").clip, 0);
        (eng.sent.clone(), eng.random.random_float(0.0, 1.0))
    };
    assert_eq!(run(false), run(true));
}

/// Both shotguns count their timers down (UseDecrement), so the gun that was drawn goes idle after
/// 1.5 seconds, and again after 20.
#[test]
fn a_drawn_shotgun_goes_idle() {
    for (class, id) in [
        ("weapon_m3", WeaponId::M3),
        ("weapon_xm1014", WeaponId::Xm1014),
    ] {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = shotgun_in_hand(&mut game, &mut eng, class, id);
        assert_eq!(eng.ent(1).expect("client 1").weaponanim, 6);
        eng.frametime = 0.1;
        for _ in 0..17 {
            game.player_post_think(&mut eng, 1);
        }
        assert_eq!(eng.ent(1).expect("client 1").weaponanim, 0, "{class}");
        let idle = game
            .state
            .weapons
            .get(item)
            .expect("the gun")
            .time_weapon_idle;
        assert!((19.0..20.0).contains(&idle), "{class}: {idle}");
    }
}
