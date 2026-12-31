//! Tests of the hostage's movement: DoFollow's early checks, the walk along the path, Wiggle's
//! draws and the decay of the queue's value. Each cites the original line it checks.

use gs_hooks::surface::{CvarRef, EngineApi};

use super::tests::{started, CT, HOSTAGE};
use super::{do_follow, nav_ready, wiggle};
use crate::consts::FL_ONGROUND;
use crate::double::Double;
use crate::Game;

/// The floor under the test world, as in localnav's tests: its top is z 0.
const FLOOR: ([f32; 3], [f32; 3]) = ([-2000.0, -2000.0, -64.0], [2000.0, 2000.0, 0.0]);

/// A round started with the floor under it, the hostage at the origin on the ground.
fn floored(game: &mut Game, eng: &mut Double) {
    // The queue reads sv_stepsize (18 in the game). Unset it is 0 and the path walk never ends.
    eng.cvar_register("sv_stepsize", "18", 0);
    started(game, eng);
    eng.walls.push(FLOOR);
    eng.set_origin(HOSTAGE, [0.0, 0.0, 0.0]);
    eng.ent_mut(HOSTAGE).expect("the hostage").flags |= FL_ONGROUND;
}

/// The CT leader of the hostage stands on the floor at `at`, and the hostage follows it.
fn lead(game: &mut Game, eng: &mut Double, at: [f32; 3]) {
    eng.set_origin(CT, at);
    eng.ent_mut(CT).expect("the leader").flags |= FL_ONGROUND;
    let h = game.state.hostages.get_mut(&HOSTAGE).expect("a hostage");
    h.follow = true;
    h.target = Some(CT);
}

/// DoFollow returns at once when the leader is within 80 units and the floor is
/// traversable to it, so the hostage takes no path and no velocity.
#[test]
fn within_80_units_on_traversable_floor_does_nothing() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    floored(&mut game, &mut eng);
    lead(&mut game, &mut eng, [50.0, 0.0, 0.0]);
    eng.set_time(10.0);

    do_follow(&mut game.state, &mut eng, HOSTAGE, &Default::default());

    assert!(!game.state.hostages[&HOSTAGE].has_path);
    assert_eq!(eng.ent(HOSTAGE).expect("the hostage").velocity, [0.0; 3]);
}

/// On open floor with the leader 300 units away, DoFollow asks for a path and gets it at
/// once, since the queue is empty and its value is low. The hostage then walks at 400 units a
/// second, the speed for a leader 250 or more away (MoveToward).
#[test]
fn open_floor_follow_gets_a_path_and_walks_at_400() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    floored(&mut game, &mut eng);
    lead(&mut game, &mut eng, [300.0, 0.0, 0.0]);
    eng.set_time(10.0);

    do_follow(&mut game.state, &mut eng, HOSTAGE, &Default::default());

    assert!(
        game.state.hostages[&HOSTAGE].has_path,
        "the path to the leader is found"
    );
    let v = eng.ent(HOSTAGE).expect("the hostage").velocity;
    let speed = (v[0] * v[0] + v[1] * v[1]).sqrt();
    assert!((speed - 400.0).abs() < 0.01, "walks at 400, got {speed}");
}

/// DoFollow: the distance to the first node is compared unrounded, so a node a hair within
/// HOSTAGE_STEPSIZE is reached, although its distance rounds to 26 as a float.
#[test]
fn a_node_a_hair_within_a_step_is_reached() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    floored(&mut game, &mut eng);
    lead(&mut game, &mut eng, [300.0, 0.0, 0.0]);
    eng.set_time(10.0);
    // 25.9999997 units from the node.
    eng.set_origin(HOSTAGE, [10.2033, 5.0, 0.0]);
    let h = game.state.hostages.get_mut(&HOSTAGE).expect("the hostage");
    h.has_path = true;
    h.last_path_check = 10.0;
    h.path_nodes = vec![[35.667_847, 10.249_464, 0.0]];

    do_follow(&mut game.state, &mut eng, HOSTAGE, &Default::default());

    let h = &game.state.hostages[&HOSTAGE];
    assert!(!h.has_path, "the path ends at its first node");
}

/// NavReady drops an airborne leader to the floor with the human hull, index 1, so the
/// path ends at the leader's feet on the floor and stays level. The point hull would end the drop
/// at the floor top, 36 units too low.
#[test]
fn nav_ready_drops_an_airborne_leader_with_the_human_hull() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    floored(&mut game, &mut eng);
    lead(&mut game, &mut eng, [300.0, 0.0, 100.0]);
    let leader = eng.ent_mut(CT).expect("the leader");
    leader.flags &= !FL_ONGROUND;
    leader.mins = [-16.0, -16.0, -36.0];
    eng.set_time(10.0);

    nav_ready(&mut game.state.hostages, &mut 0, &mut eng, HOSTAGE);

    let h = &game.state.hostages[&HOSTAGE];
    assert!(h.has_path, "the path to the leader is found");
    assert!(
        h.path_nodes.iter().all(|node| node[2] == 0.0),
        "the path stays on the floor: {:?}",
        h.path_nodes
    );
}

/// Below 110 units MoveToward walks at the distance to the leader, which the original
/// keeps in an x87 register and multiplies into the stored direction, rounding once. For the leader
/// at (87.03, 31.47, 41.7), feet 36 below, rounding the distance to f32 first gives (87.19492,
/// 31.529636).
#[test]
fn move_toward_rounds_the_walk_velocity_once() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    floored(&mut game, &mut eng);
    lead(&mut game, &mut eng, [87.03, 31.47, 41.7]);
    eng.set_time(10.0);

    do_follow(&mut game.state, &mut eng, HOSTAGE, &Default::default());

    assert!(game.state.hostages[&HOSTAGE].has_path);
    let v = eng.ent(HOSTAGE).expect("the hostage").velocity;
    assert_eq!([v[0], v[1]], [87.194_916, 31.529_634], "the walk velocity");
}

/// With cv_hostage_stop set, DoFollow drops the leader and the hostage stops following.
#[test]
fn hostage_stop_cvar_drops_the_leader() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    eng.cvar_register("hostage_ai_enable", "1", 0);
    floored(&mut game, &mut eng);
    lead(&mut game, &mut eng, [300.0, 0.0, 0.0]);
    // GameDLLInit registers hostage_stop only with hostage_ai_enable.
    eng.cvar_set_float(CvarRef::Name("hostage_stop"), 1.0);
    eng.set_time(10.0);

    do_follow(&mut game.state, &mut eng, HOSTAGE, &Default::default());

    let h = &game.state.hostages[&HOSTAGE];
    assert!(!h.follow, "the hostage stops following");
    assert_eq!(h.target, None, "the leader is dropped");
}

/// Wiggle draws two RANDOM_FLOATs in (-3, 3), y first and then x (right-to-left
/// arguments), and pushes 100 units along the normalized sum. On open floor no direction is
/// blocked, so the sum is the two draws alone.
#[test]
fn wiggle_draws_y_then_x_and_pushes_100_units() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    floored(&mut game, &mut eng);
    // A twin engine with the same history gives the two draws the hostage's wiggle will get.
    let mut twin_game = Game::default();
    let mut twin = Double::new(40);
    floored(&mut twin_game, &mut twin);
    let y = twin.random_float(-3.0, 3.0) as f32;
    let x = twin.random_float(-3.0, 3.0) as f32;
    let n = (x * x + y * y).sqrt();

    let h = game.state.hostages.get_mut(&HOSTAGE).expect("a hostage");
    wiggle(h, &mut eng, HOSTAGE);

    let v = eng.ent(HOSTAGE).expect("the hostage").velocity;
    assert!(
        (v[0] - x / n * 100.0).abs() < 1e-3,
        "x push {} vs {}",
        v[0],
        x / n * 100.0
    );
    assert!(
        (v[1] - y / n * 100.0).abs() < 1e-3,
        "y push {} vs {}",
        v[1],
        y / n * 100.0
    );
    assert_eq!(v[2], 0.0);
}

/// CLocalNav::Think takes 250 a second off m_NodeValue. The value is set after one think
/// at 4.0 so the elapsed time from there is 0.5 seconds.
#[test]
fn node_value_decays_250_a_second() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    started(&mut game, &mut eng);
    eng.set_time(4.0);
    game.state
        .nav_queue
        .think(&mut game.state.hostages, &mut eng);

    game.state.nav_queue.node_value = 1000;
    eng.set_time(4.5);
    game.state
        .nav_queue
        .think(&mut game.state.hostages, &mut eng);

    assert_eq!(game.state.nav_queue.node_value, 875);
}

/// The value is cut to an int before it is rounded: 5 less 250 times 0.0120000001 s is 1.99999997.
#[test]
fn node_value_is_cut_before_it_is_rounded() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    started(&mut game, &mut eng);
    for (time, value) in [(0.01, 5), (0.022, 5)] {
        game.state.nav_queue.node_value = value;
        eng.set_time(time);
        game.state
            .nav_queue
            .think(&mut game.state.hostages, &mut eng);
    }
    assert_eq!(game.state.nav_queue.node_value, 1);
}
