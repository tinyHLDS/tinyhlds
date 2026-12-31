//! Tests of func_vehicle: its spawn and Find, its Use (toggle, accelerator, brake, steering) and
//! sounds, Blocked, Restart and the controls entity; and through the game loop, a CT that takes
//! the controls with the use key and drives with the move keys.

use gs_hooks::surface::{CvarRef, EngineApi, GameDll};

use super::*;
use crate::consts::{IN_BACK, IN_FORWARD, IN_MOVELEFT, IN_USE, SND_STOP};
use crate::double::{Double, TraceBlock};
use crate::hostage::tests::{started, CT};
use crate::Game;

/// The T of `started` (hostage/tests.rs).
const T: u16 = 4;

fn engine() -> Double {
    let mut eng = Double::new(16);
    eng.set_time(10.0);
    eng
}

fn keys(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// A func_vehicle at `origin`, 128 long and 64 wide, with a 16-high box, spawned with `pairs`.
fn vehicle(
    state: &mut GameState,
    eng: &mut Double,
    origin: [f32; 3],
    pairs: &[(&str, &str)],
) -> u16 {
    let e = eng.create_entity().expect("a slot");
    let v = eng.ent_mut(e).expect("the slot");
    v.classname = "func_vehicle".to_string();
    v.origin = origin;
    v.mins = [-64.0, -32.0, -8.0];
    v.maxs = [64.0, 32.0, 8.0];
    let mut all = vec![("length", "128"), ("width", "64")];
    all.extend_from_slice(pairs);
    for (key, value) in &all {
        crate::entvars::apply(eng, e, key, value);
    }
    assert!(func_vehicle_spawn(state, eng, e, &keys(&all)));
    e
}

/// A flat floor under the vehicle: the TerrainFollowing trace (48 down from the origin, for a
/// height of 0) hits a plane facing up.
fn floor(eng: &mut Double, origin: [f32; 3]) {
    eng.trace_blocks.push(TraceBlock {
        end: Some([origin[0], origin[1], origin[2] - 48.0]),
        fraction: 0.5,
        normal: [0.0, 0.0, 1.0],
        ..TraceBlock::default()
    });
}

fn speed(eng: &Double, e: u16) -> f32 {
    eng.ent(e).expect("the vehicle").speed
}

/// Spawn: the top speed is 165 with no speed key, the sound set is 3 with none, and the
/// acceleration key is overwritten with 5. The sounds and the event are precached, the controls
/// box is the brush box with 72 more on top, and Find runs 0.1 s after ltime.
#[test]
fn spawn_sets_the_original_defaults_and_precaches_the_sounds() {
    let mut state = GameState::default();
    let mut eng = engine();
    let e = vehicle(&mut state, &mut eng, [0.0; 3], &[("acceleration", "9")]);

    let row = &state.vehicles[&e];
    assert_eq!(row.base_speed, 165.0);
    assert_eq!(row.sounds, 3);
    assert_eq!(row.acceleration, 5);
    assert_eq!(row.volume, 1.0);
    assert_eq!(eng.ent(e).unwrap().noise, "plats/vehicle3.wav");
    assert_eq!(row.control_mins, [-64.0, -32.0, -8.0]);
    assert_eq!(row.control_maxs, [64.0, 32.0, 80.0]);
    assert_eq!(row.think, Some(VehicleThink::Find));
    let v = eng.ent(e).unwrap();
    assert_eq!(v.impulse, 165);
    assert_eq!(v.movetype, MOVETYPE_PUSH);
    assert_eq!(v.solid, SOLID_BSP);
    assert_eq!(v.nextthink, 0.1_f32);
    assert_eq!(v.flags & FL_ALWAYSTHINK, 0);
    for s in [
        "plats/vehicle3.wav",
        "plats/vehicle_brake1.wav",
        "plats/vehicle_start1.wav",
    ] {
        assert!(eng.precached_sounds.iter().any(|p| p == s), "{s}");
    }
    assert_eq!(eng.event_names, ["events/vehicle.sc"]);
    assert_eq!(state.kind(e), Some(Kind::FuncVehicle));
}

/// Find puts the vehicle on its path_track, facing back along the track (yaw + 180). With the
/// engine off it stands there without a sound. A driver starts the engine: his ignition sample,
/// the brake sample at pitch 100 (set 3 is below 5) and the engine at its lowest pitch. Only
/// then does Find give the start speed, and the pitch follows it, 60 + 10.9 * 140 / 1500 = 61.
#[test]
fn a_vehicle_waits_on_its_track_until_a_driver_starts_the_engine() {
    let mut state = GameState::default();
    let mut eng = engine();
    let a = eng.create_entity().unwrap();
    let b = eng.create_entity().unwrap();
    for (n, name, at, target) in [
        (a, "a", [0.0, 0.0, 0.0], "b"),
        (b, "b", [100.0, 0.0, 0.0], ""),
    ] {
        let v = eng.ent_mut(n).unwrap();
        v.targetname = name.to_string();
        v.target = target.to_string();
        v.origin = at;
        assert!(pathtrack::path_track_spawn(&mut state, &mut eng, n, &[]));
    }
    pathtrack::activate_all(&mut state, &mut eng);
    let e = eng.create_entity().unwrap();
    eng.ent_mut(e).unwrap().target = "a".to_string();
    assert!(func_vehicle_spawn(
        &mut state,
        &mut eng,
        e,
        &keys(&[("length", "50"), ("height", "8"), ("startspeed", "10.9")])
    ));

    think(&Default::default(), &mut state, &mut eng, e);

    let v = eng.ent(e).unwrap();
    assert_eq!(v.origin, [0.0, 0.0, 8.0]);
    assert_eq!(v.angles, [0.0, 180.0, 0.0]);
    assert_eq!(v.speed, 0.0);
    assert_eq!(state.vehicles[&e].think, Some(VehicleThink::Next));
    assert!(eng.sounds.is_empty());

    start_engine(&mut state, &mut eng, e, CT);

    assert_eq!(driver(&state, e), Some(CT));
    assert_eq!(
        eng.sounds,
        [
            (
                CT,
                CHAN_ITEM,
                SOUND_IGNITION.to_string(),
                0.8,
                ATTN_NORM,
                0,
                100
            ),
            (
                e,
                CHAN_ITEM,
                SOUND_BRAKE.to_string(),
                1.0,
                ATTN_NORM,
                0,
                100
            ),
            (
                e,
                CHAN_STATIC,
                "plats/vehicle3.wav".to_string(),
                1.0,
                ATTN_NORM,
                0,
                60
            ),
        ]
    );

    find(&mut state, &mut eng, e);
    assert_eq!(speed(&eng, e), 10.9);
    update_sound(state.vehicles.get_mut(&e).unwrap(), &mut eng, e);
    assert_eq!(eng.sounds.last().unwrap().6, 61);

    // A second driver does not start it again.
    eng.sounds.clear();
    start_engine(&mut state, &mut eng, e, T);
    assert_eq!(driver(&state, e), Some(T));
    assert!(eng.sounds.is_empty());
}

/// A driver that gets out of a slow vehicle stops it and its engine. A vehicle at 50 or more
/// rolls on.
#[test]
fn a_slow_vehicle_is_parked_by_the_driver_that_gets_out() {
    for (at, runs) in [(49.9, false), (-50.0, true)] {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = vehicle(&mut state, &mut eng, [0.0; 3], &[]);
        start_engine(&mut state, &mut eng, e, CT);
        state.vehicles.get_mut(&e).unwrap().think = Some(VehicleThink::Next);
        eng.ent_mut(e).unwrap().speed = at;
        eng.sounds.clear();

        park(&mut state, &mut eng, e);

        assert_eq!(driver(&state, e), None);
        assert_eq!(speed(&eng, e), if runs { at } else { 0.0 });
        let row = &state.vehicles[&e];
        assert_eq!((row.engine_on, row.sound_playing), (runs, runs));
        assert_eq!(row.think.is_some(), runs);
        assert_eq!(eng.sounds.iter().any(|s| s.5 == SND_STOP), !runs);
    }
}

/// A toggle starts the vehicle at its top speed and runs Next; a second stops it, zeroes its
/// velocity, clears its think, and stops the sound.
#[test]
fn a_toggle_starts_it_at_the_top_speed_and_a_second_stops_it() {
    let mut state = GameState::default();
    let mut eng = engine();
    let e = vehicle(&mut state, &mut eng, [0.0; 3], &[]);
    floor(&mut eng, [0.0; 3]);

    vehicle_use(
        &Default::default(),
        &mut state,
        &mut eng,
        e,
        UseType::Toggle,
    );
    // Next's first accelerator decay takes 20 off at once.
    assert_eq!(speed(&eng, e), 145.0);
    let v = eng.ent(e).unwrap();
    // On a floor the vehicle drives along -x, its back.
    assert_eq!(v.velocity, [-145.0, 0.0, 0.0]);
    assert_ne!(v.flags & FL_ALWAYSTHINK, 0);
    assert!(state.vehicles[&e].sound_playing);

    vehicle_use(
        &Default::default(),
        &mut state,
        &mut eng,
        e,
        UseType::Toggle,
    );
    let v = eng.ent(e).unwrap();
    assert_eq!(
        (v.speed, v.velocity, v.avelocity),
        (0.0, [0.0; 3], [0.0; 3])
    );
    assert_eq!(state.vehicles[&e].think, None);
    let last = eng.sounds.last().unwrap();
    assert_eq!(
        (last.0, last.1, last.2.as_str(), last.5),
        (e, CHAN_STATIC, "plats/vehicle3.wav", SND_STOP)
    );
}

/// The accelerator (USE_SET 1): below speed 10 the fraction of the top speed gains
/// acceleration * 0.0006 + 0.002142857142857143. The fraction is stored as a float before the top
/// speed of 165 multiplies it. The first press also runs Next's accelerator decay, which takes
/// the speed back to 0; the decay then waits 0.25 s, so the second press keeps its gain.
#[test]
fn the_accelerator_adds_the_original_step_and_the_brake_backs_off() {
    let mut state = GameState::default();
    let mut eng = engine();
    let e = vehicle(&mut state, &mut eng, [0.0; 3], &[]);
    floor(&mut eng, [0.0; 3]);
    let stored = |ratio: f64| (f64::from(ratio as f32) * 165.0) as f32;

    vehicle_use(
        &Default::default(),
        &mut state,
        &mut eng,
        e,
        UseType::Set(1.0),
    );
    assert_eq!(speed(&eng, e), 0.0);
    vehicle_use(
        &Default::default(),
        &mut state,
        &mut eng,
        e,
        UseType::Set(1.0),
    );
    let first = stored(5.0 * 0.0006 + 0.0 + 0.002142857142857143);
    assert_eq!(speed(&eng, e), first);
    vehicle_use(
        &Default::default(),
        &mut state,
        &mut eng,
        e,
        UseType::Set(1.0),
    );
    let ratio = f64::from(first) / 165.0;
    let second = stored(5.0 * 0.0006 + ratio + 0.002142857142857143);
    assert_eq!(speed(&eng, e), second);

    // The brake: a positive fraction loses 0.0125.
    vehicle_use(
        &Default::default(),
        &mut state,
        &mut eng,
        e,
        UseType::Set(-1.0),
    );
    assert_eq!(speed(&eng, e), stored(f64::from(second) / 165.0 - 0.0125));

    // 3.125 is 0.0125 of 250: the x87 quotient leaves a tiny rest, where doubles give 0.
    state.vehicles.get_mut(&e).expect("the vehicle").base_speed = 250.0;
    eng.ent_mut(e).unwrap().speed = 3.125;
    vehicle_use(
        &Default::default(),
        &mut state,
        &mut eng,
        e,
        UseType::Set(-1.0),
    );
    assert_eq!(speed(&eng, e).to_bits(), 0xa547_f380);
    state.vehicles.get_mut(&e).expect("the vehicle").base_speed = 165.0;

    // From rest the brake backs off: 0 loses 0.0075.
    halt(&mut eng, e);
    vehicle_use(
        &Default::default(),
        &mut state,
        &mut eng,
        e,
        UseType::Set(-1.0),
    );
    assert_eq!(speed(&eng, e), stored(-0.0075));

    // A press on the original server with a top speed of 1000.
    state.vehicles.get_mut(&e).expect("the vehicle").base_speed = 1000.0;
    halt(&mut eng, e);
    vehicle_use(
        &Default::default(),
        &mut state,
        &mut eng,
        e,
        UseType::Set(1.0),
    );
    assert_eq!(speed(&eng, e), 5.142_857_6);
}

/// Steering: USE_SET 20 turns one step left and 30 one step right, at most one step each
/// 0.05 s, up to 8.
#[test]
fn steering_takes_one_step_each_twentieth_of_a_second() {
    let mut state = GameState::default();
    let mut eng = engine();
    let e = vehicle(&mut state, &mut eng, [0.0; 3], &[]);

    vehicle_use(
        &Default::default(),
        &mut state,
        &mut eng,
        e,
        UseType::Set(20.0),
    );
    vehicle_use(
        &Default::default(),
        &mut state,
        &mut eng,
        e,
        UseType::Set(20.0),
    );
    assert_eq!(state.vehicles[&e].turn_angle, 1);
    for n in 1..=10 {
        eng.set_time(10.0 + 0.06 * n as f32);
        vehicle_use(
            &Default::default(),
            &mut state,
            &mut eng,
            e,
            UseType::Set(20.0),
        );
    }
    assert_eq!(state.vehicles[&e].turn_angle, 8);
    eng.set_time(11.0);
    vehicle_use(
        &Default::default(),
        &mut state,
        &mut eng,
        e,
        UseType::Set(30.0),
    );
    assert_eq!(state.vehicles[&e].turn_angle, 7);
}

/// Once the sound plays, UpdateSound changes its pitch and volume, and sends no event. At 1500
/// the pitch is 200, and a pitch of 100 goes out as 99.
#[test]
fn a_playing_sound_changes_its_pitch() {
    let mut state = GameState::default();
    let mut eng = engine();
    let e = vehicle(&mut state, &mut eng, [0.0; 3], &[("volume", "5")]);
    let row = state.vehicles.get_mut(&e).unwrap();
    row.sound_playing = true;
    for (speed, pitch) in [(1500.0, 200), (430.0, 99), (-441.0, 101)] {
        eng.ent_mut(e).unwrap().speed = speed;
        update_sound(row, &mut eng, e);
        let flags = SND_CHANGE_PITCH | SND_CHANGE_VOL;
        let sample = "plats/vehicle3.wav".to_string();
        assert_eq!(
            eng.sounds.last(),
            Some(&(e, CHAN_STATIC, sample, 0.5, ATTN_NORM, flags, pitch))
        );
    }
    assert!(eng.events.is_empty());
}

/// The `noise` entvar seeds the engine sample. The original turns a zero sound set into its default
/// set 3 at Spawn, but a set outside 1..6 leaves `noise` for UpdateSound and Restart.
#[test]
fn noise_key_is_seeded_and_only_the_six_sound_sets_overwrite_it() {
    let mut state = GameState::default();
    let mut eng = engine();
    let defaulted = vehicle(
        &mut state,
        &mut eng,
        [0.0; 3],
        &[("sounds", "0"), ("noise", "plats/map_engine.wav")],
    );
    assert_eq!(state.vehicles[&defaulted].sounds, 3);
    assert_eq!(eng.ent(defaulted).unwrap().noise, "plats/vehicle3.wav");

    let e = vehicle(
        &mut state,
        &mut eng,
        [100.0, 0.0, 0.0],
        &[("sounds", "7"), ("noise", "plats/map_engine.wav")],
    );
    assert_eq!(eng.ent(e).unwrap().noise, "plats/map_engine.wav");
    assert!(!eng
        .precached_sounds
        .iter()
        .any(|sample| sample == "plats/map_engine.wav"));

    update_sound(state.vehicles.get_mut(&e).unwrap(), &mut eng, e);
    assert_eq!(
        eng.sounds.last(),
        Some(&(
            e,
            CHAN_STATIC,
            "plats/map_engine.wav".to_string(),
            1.0,
            ATTN_NORM,
            0,
            60,
        ))
    );
    vehicle_restart(&mut state, &mut eng, e);
    assert_eq!(
        eng.sounds.last(),
        Some(&(
            e,
            CHAN_STATIC,
            "plats/map_engine.wav".to_string(),
            0.0,
            0.0,
            SND_STOP,
            PITCH_NORM,
        ))
    );
}

/// Restart stops the vehicle and its engine, drops its driver, puts it back at its placed
/// origin, stops the engine sound and thinks Find again.
#[test]
fn restart_puts_it_back_and_stops_the_sound() {
    let mut state = GameState::default();
    let mut eng = engine();
    let e = vehicle(&mut state, &mut eng, [5.0, 6.0, 7.0], &[]);
    eng.ent_mut(e).unwrap().origin = [50.0, 0.0, 0.0];
    eng.ent_mut(e).unwrap().speed = 100.0;
    let row = state.vehicles.get_mut(&e).unwrap();
    row.sound_playing = true;
    row.engine_on = true;
    row.driver = Some(CT);

    vehicle_restart(&mut state, &mut eng, e);

    let v = eng.ent(e).unwrap();
    assert_eq!((v.origin, v.speed), ([5.0, 6.0, 7.0], 0.0));
    let row = &state.vehicles[&e];
    assert_eq!((row.driver, row.think), (None, Some(VehicleThink::Find)));
    assert!(!row.sound_playing && !row.engine_on);
    assert_eq!(
        eng.sounds.last().cloned().unwrap(),
        (
            e,
            CHAN_STATIC,
            "plats/vehicle3.wav".to_string(),
            0.0,
            0.0,
            SND_STOP,
            PITCH_NORM
        )
    );
}

/// func_vehiclecontrols gives its target vehicle its box, moved by its offset from the vehicle's
/// placed origin, and is removed.
#[test]
fn vehiclecontrols_set_the_box_and_are_removed() {
    let mut state = GameState::default();
    let mut eng = engine();
    let e = vehicle(&mut state, &mut eng, [10.0, 0.0, 0.0], &[]);
    eng.ent_mut(e).unwrap().targetname = "car".to_string();
    let c = eng.create_entity().unwrap();
    {
        let v = eng.ent_mut(c).unwrap();
        v.classname = "func_vehiclecontrols".to_string();
        v.target = "car".to_string();
        v.origin = [30.0, 0.0, 0.0];
        v.mins = [-4.0, -4.0, 0.0];
        v.maxs = [4.0, 4.0, 40.0];
    }
    assert!(func_vehiclecontrols_spawn(&mut state, &mut eng, c, &[]));

    vehicle_controls_find(&mut state, &mut eng, c);

    assert_eq!(state.vehicles[&e].control_mins, [16.0, -4.0, 0.0]);
    assert_eq!(state.vehicles[&e].control_maxs, [24.0, 4.0, 40.0]);
    assert!(eng.marked_for_removal(c));
}

/// The vehicle under the CT, at the controls (the CT is 44 above the origin, in the box with
/// 72 on top), on a floor.
fn under_ct(game: &mut Game, eng: &mut Double) -> u16 {
    started(game, eng);
    let origin = [1088.0, -1030.0, 180.0];
    let e = vehicle(&mut game.state, eng, origin, &[]);
    floor(eng, origin);
    let v = eng.ent_mut(CT).unwrap();
    v.origin = [1088.0, -1030.0, 224.0];
    // It looks away from the map's hostage, so the use search finds nothing.
    v.v_angle = [0.0, 270.0, 0.0];
    v.groundentity = Some(e);
    v.flags |= FL_ONGROUND;
    e
}

/// One frame with `button` down: PreThink, then PostThink, which runs PlayerUse.
fn frame(game: &mut Game, eng: &mut Double, button: i32) {
    eng.ent_mut(CT).unwrap().button = button;
    game.players.get_mut(&CT).unwrap().next_attack = 0.0;
    game.player_pre_think(eng, CT);
    game.player_post_think(eng, CT);
}

/// The use press starts the vehicle with plats/vehicle_ignition.wav and makes the CT its driver.
/// iuser4 names the vehicle to his client. Held keys drive it each frame: forward accelerates, a
/// left steers one step, back brakes. A second use press lets go and the vehicle has no driver.
#[test]
fn a_ct_takes_the_controls_and_drives_with_the_held_keys() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    let e = under_ct(&mut game, &mut eng);
    frame(&mut game, &mut eng, 0);
    eng.sounds.clear();

    frame(&mut game, &mut eng, IN_USE);
    assert!(game.players[&CT].on_train);
    assert_eq!(driver(&game.state, e), Some(CT));
    assert!(eng.sounds.iter().any(|s| s.0 == CT
        && s.1 == CHAN_ITEM
        && s.2 == "plats/vehicle_ignition.wav"
        && s.3 == 0.8));
    let under = eng.ent(CT).unwrap().iuser4;
    assert_eq!(under, i32::from(e), "the vehicle that the CT stands on");

    // Held, not pressed: the first frame's gain is eaten by the decay, the second keeps it.
    frame(&mut game, &mut eng, IN_FORWARD);
    frame(&mut game, &mut eng, IN_FORWARD);
    let ratio = (5.0 * 0.0006 + 0.0 + 0.002142857142857143) as f32;
    let first = (f64::from(ratio) * 165.0) as f32;
    assert_eq!(speed(&eng, e), first);
    assert_eq!(eng.ent(e).unwrap().velocity, [-first, 0.0, 0.0]);

    frame(&mut game, &mut eng, IN_FORWARD | IN_MOVELEFT);
    assert_eq!(game.state.vehicles[&e].turn_angle, 1);

    frame(&mut game, &mut eng, IN_BACK);
    assert!(speed(&eng, e) < first * 2.0);

    frame(&mut game, &mut eng, IN_USE);
    assert!(!game.players[&CT].on_train);
    assert_eq!(driver(&game.state, e), None);
}

/// With mp_legacy_vehicle_block 0 the vehicle keeps the driver that got out, and its engine runs
/// on.
#[test]
fn without_the_legacy_block_the_driver_stays_the_driver() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    let e = under_ct(&mut game, &mut eng);
    eng.cvar_set_float(CvarRef::Name("mp_legacy_vehicle_block"), 0.0);
    frame(&mut game, &mut eng, 0);
    frame(&mut game, &mut eng, IN_USE);
    frame(&mut game, &mut eng, 0);
    eng.sounds.clear();

    frame(&mut game, &mut eng, IN_USE);
    assert!(!game.players[&CT].on_train);
    assert_eq!(driver(&game.state, e), Some(CT));
    assert!(eng.sounds.iter().all(|s| s.5 != SND_STOP));
}

/// Blocked: a blocker riding the vehicle takes its velocity. Anything else is thrown off at the
/// vehicle's dmg and 300 up, and the vehicle keeps 85% of its velocity. A blocker outside the
/// box of the back corners takes 150 crush damage from the vehicle, and the kill is the
/// driver's.
#[test]
fn blocked_throws_the_blocker_and_crushes_it_for_the_driver() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    let e = under_ct(&mut game, &mut eng);
    frame(&mut game, &mut eng, IN_USE);
    let origin = eng.ent(e).unwrap().origin;
    eng.ent_mut(e).unwrap().dmg = 50.0;

    // The CT rides it.
    eng.ent_mut(e).unwrap().velocity = [-100.0, 0.0, 0.0];
    game.blocked(&mut eng, e, CT);
    assert_eq!(eng.ent(CT).unwrap().velocity, [-100.0, 0.0, 0.0]);

    // The T, 200 ahead on x, is outside the box.
    let v = eng.ent_mut(T).unwrap();
    v.origin = [origin[0] + 200.0, origin[1], origin[2]];
    v.flags &= !FL_ONGROUND;
    v.health = 1000.0;
    let frags = eng.ent(CT).unwrap().frags;
    game.blocked(&mut eng, e, T);

    assert_eq!(eng.ent(T).unwrap().velocity, [50.0, 0.0, 300.0]);
    assert_eq!(eng.ent(e).unwrap().velocity, [-100.0 * 0.85_f32, 0.0, 0.0]);

    // A death may throw the body its own way, so the kill is a second block.
    eng.ent_mut(T).unwrap().health = 100.0;
    game.blocked(&mut eng, e, T);
    assert!(eng.ent(T).unwrap().health <= 0.0, "150 crushes the T");
    assert_eq!(
        eng.ent(CT).unwrap().frags,
        frags + 1.0,
        "the driver takes the kill"
    );
}

/// The throw is `(other - origin).Normalize * dmg`, rounded once in x and y, and once with the 300
/// in z.
#[test]
fn blocked_rounds_the_throw_once() {
    let mut state = GameState::default();
    let mut eng = engine();
    let e = vehicle(&mut state, &mut eng, [47.27, -82.81, 187.79], &[]);
    let v = eng.ent_mut(e).unwrap();
    v.origin = [47.27, -82.81, 187.79];
    v.dmg = 50.0;
    eng.ent_mut(T).unwrap().origin = [-209.8, -27.5, 74.7];
    vehicle_blocked(
        &mut state,
        &mut crate::actors::Tables::with_players(&[]).actors(),
        &mut eng,
        e,
        T,
    );
    assert_eq!(
        eng.ent(T).unwrap().velocity.map(f32::to_bits),
        [0xc233_9e48, 0x411a_9558, 0x438c_1f71]
    );
}

/// A blocker inside the box of the back corners is thrown off but takes no damage.
#[test]
fn blocked_spares_a_blocker_inside_the_box() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    let e = under_ct(&mut game, &mut eng);
    let origin = eng.ent(e).unwrap().origin;
    let v = eng.ent_mut(T).unwrap();
    v.origin = [origin[0] + 10.0, origin[1], origin[2] + 10.0];
    v.flags &= !FL_ONGROUND;
    let health = v.health;

    game.blocked(&mut eng, e, T);

    assert_eq!(eng.ent(T).unwrap().health, health);
    assert_eq!(eng.ent(T).unwrap().velocity[2], 300.0);
}

/// The limit of a medium turn is 0.9 of the top speed, rounded to a float. At a top speed of 51 the
/// speed nearest to it is not over it and stays; the next float is cut (CheckTurning).
#[test]
fn a_turn_compares_the_speed_with_its_limit_as_floats() {
    let mut state = GameState::default();
    let mut eng = engine();
    let e = vehicle(&mut state, &mut eng, [0.0; 3], &[("speed", "51")]);
    let row = state.vehicles.get_mut(&e).unwrap();
    row.accelerator_decay = 20.0;
    for (from, to) in [(0x4237_999a, 0x4237_999a), (0x4237_999b, 0x4223_3335)] {
        row.turn_angle = 3;
        eng.ent_mut(e).unwrap().speed = f32::from_bits(from);
        next(&Default::default(), row, &mut eng, e);
        assert_eq!(speed(&eng, e).to_bits(), to);
    }
}

/// The turn toward a slope is int(vy * 10) with a double vy. Here vy is the float 9.9, just under
/// 9.9, which gives 98. A float product is 99 (Next).
#[test]
fn the_turn_toward_a_slope_truncates_a_double_product() {
    let mut state = GameState::default();
    let mut eng = engine();
    let e = vehicle(&mut state, &mut eng, [0.0; 3], &[]);
    floor(&mut eng, [0.0; 3]);
    eng.trace_blocks.last_mut().unwrap().normal = pathtrack::unit([67.0, -15.0, 100.0]);
    let v = eng.ent_mut(e).unwrap();
    v.angles = [0.0, 14.6, 0.0];
    v.speed = 100.0;
    let row = state.vehicles.get_mut(&e).unwrap();
    row.accelerator_decay = 20.0;
    next(&Default::default(), row, &mut eng, e);
    assert_eq!(eng.ent(e).unwrap().avelocity[1], 98.0);
}

/// The volume key is tenths of the full volume, kept within 0 and 1. A volume of 0 is the full
/// one (Precache).
#[test]
fn the_volume_key_stays_within_the_full_volume() {
    for (key, volume) in [("40", 1.0), ("-5", 1.0), ("5", 0.5)] {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = vehicle(&mut state, &mut eng, [0.0; 3], &[("volume", key)]);
        start_engine(&mut state, &mut eng, e, CT);
        assert_eq!(eng.sounds.last().unwrap().3, volume, "volume {key}");
    }
}

/// A vehicle that bounces between two walls stops at the third hit. A step with a clear way ahead
/// starts the count again.
#[test]
fn the_third_wall_in_a_row_stops_the_vehicle() {
    let wall = |end: [f32; 3], x: f32| TraceBlock {
        end: Some(end),
        fraction: 0.5,
        normal: [x, 0.0, 0.0],
        ..TraceBlock::default()
    };
    // It drives along -x: the front left corner is at -64, -32 and the back left one at 64, -32.
    let walls = [
        wall([-80.0, -32.0, 16.0], 1.0),
        wall([80.0, -32.0, 16.0], -1.0),
    ];
    let mut state = GameState::default();
    let mut eng = engine();
    let e = vehicle(&mut state, &mut eng, [0.0; 3], &[]);
    let row = state.vehicles.get_mut(&e).unwrap();
    row.accelerator_decay = 100.0;
    eng.ent_mut(e).unwrap().speed = 100.0;
    let mut speeds = Vec::new();
    for clear in [false, false, true, false, false, false] {
        eng.trace_blocks.clear();
        floor(&mut eng, [0.0; 3]);
        if !clear {
            eng.trace_blocks.extend(walls.clone());
        }
        next(&Default::default(), row, &mut eng, e);
        speeds.push(speed(&eng, e));
    }
    assert_eq!(speeds, [-100.0, 100.0, 100.0, -100.0, 100.0, 0.0]);
    assert_eq!(eng.ent(e).unwrap().avelocity, [0.0; 3]);
}

/// A vehicle that glances along a wall loses 1% of its speed, rounded once from the x87 product:
/// the f64 product of this speed lies halfway between two floats.
#[test]
fn a_glanced_wall_takes_one_percent_of_the_speed() {
    let mut state = GameState::default();
    let mut eng = engine();
    let e = vehicle(&mut state, &mut eng, [0.0; 3], &[]);
    let row = state.vehicles.get_mut(&e).unwrap();
    row.accelerator_decay = 100.0;
    eng.ent_mut(e).unwrap().speed = f32::from_bits(0x42d0_2942);
    eng.trace_blocks.push(TraceBlock {
        end: Some([-80.0, -32.0, 16.0]),
        fraction: 0.5,
        normal: [0.0, 1.0, 0.0],
        ..TraceBlock::default()
    });
    next(&Default::default(), row, &mut eng, e);
    assert_eq!(speed(&eng, e).to_bits(), 0x42ce_145d);
}

/// The box that spares a blocker is twice as high as the vehicle, in fractions of a unit too:
/// 33.2 for a vehicle 16.6 high.
#[test]
fn blocked_spares_a_blocker_up_to_twice_the_height() {
    for (up, hurt) in [(32.6, false), (33.4, true)] {
        let mut game = Game::default();
        let mut eng = Double::new(40);
        let e = under_ct(&mut game, &mut eng);
        let v = eng.ent_mut(e).unwrap();
        (v.mins[2], v.maxs[2]) = (-8.3, 8.3);
        let origin = v.origin;
        let v = eng.ent_mut(T).unwrap();
        v.origin = [origin[0] + 10.0, origin[1], origin[2] + up];
        v.flags &= !FL_ONGROUND;
        v.health = 1000.0;
        game.blocked(&mut eng, e, T);
        assert_eq!(eng.ent(T).unwrap().health < 1000.0, hurt, "{up} up");
    }
}

/// Without `mp_legacy_vehicle_block` a player is only hurt by a driver that may hurt him, and a
/// hostage is hurt by the driver, who pays for it.
#[test]
fn without_the_legacy_block_the_driver_does_the_damage() {
    use crate::hostage::tests::{HOSTAGE, T as ENEMY};
    let run = |driver: Option<u16>, other: u16, legacy: f32| {
        let mut game = Game::default();
        let mut eng = Double::new(40);
        let e = under_ct(&mut game, &mut eng);
        eng.cvar_set_float(CvarRef::Name("mp_legacy_vehicle_block"), legacy);
        game.state.vehicles.get_mut(&e).unwrap().driver = driver;
        game.players.get_mut(&CT).unwrap().account = 1000;
        let origin = eng.ent(e).unwrap().origin;
        let v = eng.ent_mut(other).unwrap();
        v.origin = [origin[0] + 200.0, origin[1], origin[2]];
        v.flags &= !FL_ONGROUND;
        v.health = 1000.0;
        game.blocked(&mut eng, e, other);
        let hurt = eng.ent(other).unwrap().health < 1000.0;
        (hurt, game.players[&CT].account)
    };
    assert_eq!(run(None, ENEMY, 0.0), (false, 1000));
    assert_eq!(run(None, ENEMY, 1.0), (true, 1000));
    assert_eq!(run(Some(CT), ENEMY, 0.0), (true, 1000));
    assert_eq!(run(Some(CT), HOSTAGE, 1.0), (true, 1000));
    let (hurt, account) = run(Some(CT), HOSTAGE, 0.0);
    assert!(hurt && account < 1000, "the driver pays: {account}");
    assert_eq!(run(None, HOSTAGE, 0.0), (true, 1000));
}
