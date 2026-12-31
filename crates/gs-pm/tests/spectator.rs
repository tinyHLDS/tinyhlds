//! The observer branch of PM_PlayerMove on the testroom map: what a client sees of an observer's
//! move. The bit-exact comparison with the original is the recording.rs
//! (`spectator_sequence_matches_the_recording`); these tests check the behavior by hand.

use gs_bsp::Bsp;
use gs_pm::{MoveVars, Physent, Physents, PlayerMove, Silent, UserCmd, World, OBS_ROAMING};

/// SOLID_SLIDEBOX, the solid of a player edict.
const SOLID_SLIDEBOX: i32 = 3;
/// `OBS_IN_EYE`: the observer sees through its target's eyes.
const OBS_IN_EYE: i32 = 4;

fn testroom() -> Bsp {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = root.join("testdata/maps/testroom.bsp");
    Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map")
}

/// The CS movevars, with the spectator cap under sv_maxspeed so it is the one that holds.
fn movevars() -> MoveVars {
    MoveVars {
        gravity: 800.0,
        stopspeed: 75.0,
        maxspeed: 320.0,
        accelerate: 5.0,
        airaccelerate: 10.0,
        friction: 4.0,
        edgefriction: 2.0,
        bounce: 1.0,
        stepsize: 18.0,
        maxvelocity: 2000.0,
        rollangle: 0.0,
        rollspeed: 0.0,
        footsteps: true,
        spectatormaxspeed: 200.0,
    }
}

/// An observer as StartObserver leaves it (MOVETYPE_NONE, health 1, so not dead) in observer mode
/// `iuser1` watching edict `iuser2`.
fn observer(origin: [f32; 3], iuser1: i32, iuser2: i32) -> PlayerMove {
    PlayerMove {
        origin,
        movetype: gs_pm::MOVETYPE_NONE,
        onground: -1,
        iuser1,
        iuser2,
        ..PlayerMove::default()
    }
}

/// Forward at yaw 0, level: +x.
fn forward(msec: u8) -> UserCmd {
    UserCmd {
        msec,
        forwardmove: 400.0,
        ..UserCmd::default()
    }
}

/// An open point of the room with a wall ahead along +x: the point and the x where
/// the standing hull's trace along +x stops.
fn open_point_before_a_wall(world: &Physents) -> ([f32; 3], f32) {
    let model = &testroom().models[0];
    let (mins, maxs) = (model.mins, model.maxs);
    for i in 1..16 {
        for j in 1..16 {
            for k in 1..8 {
                let p = [
                    mins[0] + (maxs[0] - mins[0]) * i as f32 / 16.0,
                    mins[1] + (maxs[1] - mins[1]) * j as f32 / 16.0,
                    mins[2] + (maxs[2] - mins[2]) * k as f32 / 8.0,
                ];
                if world.point_solid(0, p) {
                    continue;
                }
                let tr = world.trace(0, p, [p[0] + 4096.0, p[1], p[2]]);
                if tr.fraction < 1.0 && tr.end_pos[0] - p[0] > 64.0 {
                    return (p, tr.end_pos[0]);
                }
            }
        }
    }
    panic!("testroom has no open point with a wall ahead along +x");
}

/// A roaming observer (OBS_ROAMING) holding forward flies through the wall the walk stops at, as
/// noclip does: the origin moves along the velocity with no trace. The wish speed is capped at
/// sv_spectatormaxspeed, but the speed never reaches the cap: each frame the friction of 1.5 times
/// sv_friction takes 6% of it and the acceleration adds 5 * 0.01 * 200, so it settles at 10 / 0.06
/// = 166.67 units per second.
#[test]
fn a_roaming_observer_flies_through_a_wall_at_the_spectator_speed() {
    let bsp = testroom();
    let world = Physents::world(&bsp).expect("world");
    let mv = movevars();
    let (start, wall_x) = open_point_before_a_wall(&world);
    let mut pm = observer(start, OBS_ROAMING, 0);
    let mut was_in_solid = false;
    for _ in 0..400 {
        let before = pm.origin[0];
        gs_pm::player_move(&mut pm, forward(10), &mv, &world, &mut Silent::default());
        assert!(
            pm.origin[0] > before,
            "the observer stopped at {:?}",
            pm.origin
        );
        was_in_solid |= world.point_solid(0, pm.origin);
        if pm.origin[0] > wall_x + 64.0 {
            break;
        }
    }
    assert!(
        pm.origin[0] > wall_x + 64.0,
        "the observer did not pass the wall at x {wall_x}: {:?}",
        pm.origin
    );
    assert!(was_in_solid, "the observer never crossed solid");
    assert_eq!(
        pm.origin[1..],
        start[1..],
        "a level forward move keeps y and z"
    );
    let speed = pm.velocity[0];
    let settled = mv.accelerate * mv.spectatormaxspeed / (1.5 * mv.friction);
    assert!(
        (speed - settled).abs() < 0.01,
        "speed {speed}, want {settled}"
    );

    // Released, the friction stops it: 6 * 75 per second at most once under 75.
    for _ in 0..200 {
        gs_pm::player_move(
            &mut pm,
            forward(10).with_no_move(),
            &mv,
            &world,
            &mut Silent::default(),
        );
    }
    assert_eq!(pm.velocity, [0.0; 3], "the observer kept drifting");
}

trait NoMove {
    fn with_no_move(self) -> Self;
}

impl NoMove for UserCmd {
    fn with_no_move(self) -> Self {
        UserCmd {
            forwardmove: 0.0,
            ..self
        }
    }
}

fn player_at(info: i32, origin: [f32; 3], angles: [f32; 3]) -> Physent {
    Physent {
        model: None,
        model_bsp: None,
        origin,
        angles,
        solid: SOLID_SLIDEBOX,
        skin: 0,
        info,
        mins: gs_pm::PLAYER_MINS[0],
        maxs: gs_pm::PLAYER_MAXS[0],
        studio: false,
        player: true,
    }
}

/// An observer in a chase or in-eye mode does not move with its command: it takes the origin and
/// angles of its target's physent and no velocity, so its PVS is the target's. With no physent for
/// iuser2 or iuser2 of 0, the move leaves it where it was.
#[test]
fn a_chasing_observer_takes_its_targets_place_and_ignores_its_command() {
    let bsp = testroom();
    let mv = movevars();
    let mut world = Physents::world(&bsp).expect("world");
    let (start, _) = open_point_before_a_wall(&world);
    let target_origin = [start[0] + 40.0, start[1] + 8.0, start[2]];
    let target_angles = [-3.0, 75.0, 0.0];
    world
        .push(player_at(5, target_origin, target_angles))
        .expect("a box has no model");
    world
        .push(player_at(
            6,
            [start[0], start[1] + 64.0, start[2]],
            [0.0; 3],
        ))
        .expect("a box has no model");

    let mut pm = observer(start, OBS_IN_EYE, 5);
    pm.velocity = [100.0, 0.0, 0.0];
    gs_pm::player_move(&mut pm, forward(10), &mv, &world, &mut Silent::default());
    assert_eq!(pm.origin, target_origin);
    assert_eq!(pm.angles, target_angles);
    assert_eq!(pm.velocity, [0.0; 3]);

    for iuser2 in [7, 0] {
        let mut pm = observer(start, OBS_IN_EYE, iuser2);
        pm.velocity = [100.0, 0.0, 0.0];
        gs_pm::player_move(&mut pm, forward(10), &mv, &world, &mut Silent::default());
        assert_eq!(pm.origin, start, "iuser2 {iuser2}: the observer moved");
        assert_eq!(pm.velocity, [100.0, 0.0, 0.0], "iuser2 {iuser2}");
    }
}

/// An observer with iuser3 set that is not DEAD_DEAD takes the walk instead of the observer move:
/// gravity pulls it down. With deadflag DEAD_DEAD the observer move runs and it hangs in the air.
#[test]
fn an_observer_with_iuser3_walks_unless_dead_dead() {
    let bsp = testroom();
    let world = Physents::world(&bsp).expect("world");
    let mv = movevars();
    let (start, _) = open_point_before_a_wall(&world);

    let mut walking = observer(start, OBS_ROAMING, 0);
    walking.iuser3 = 1;
    walking.movetype = gs_pm::MOVETYPE_WALK;
    gs_pm::player_move(
        &mut walking,
        UserCmd {
            msec: 10,
            ..UserCmd::default()
        },
        &mv,
        &world,
        &mut Silent::default(),
    );
    assert!(
        walking.velocity[2] < 0.0 || walking.onground != -1,
        "the walk did not run: {walking:?}"
    );

    let mut dead = observer(start, OBS_ROAMING, 0);
    dead.iuser3 = 1;
    dead.deadflag = gs_pm::DEAD_DEAD;
    gs_pm::player_move(
        &mut dead,
        UserCmd {
            msec: 10,
            ..UserCmd::default()
        },
        &mv,
        &world,
        &mut Silent::default(),
    );
    assert_eq!(dead.origin, start);
    assert_eq!(dead.velocity, [0.0; 3]);
}
