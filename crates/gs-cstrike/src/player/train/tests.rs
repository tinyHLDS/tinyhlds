//! Tests of the train controls through the game loop: a CT standing on a func_tracktrain takes
//! its controls with the use key, steps its speed with forward and back, and lets go with use, by
//! jumping off, or when the train's controls are dead.

use gs_hooks::surface::{EngineApi, GameDll, MsgDest};

use super::*;
use crate::consts::{FL_ONTRAIN, IN_USE};
use crate::double::Double;
use crate::hostage::tests::{started, CT};
use crate::player::usermsg::Msg;
use crate::Game;

/// The CT stands at (1088, -1030, 224), 44 units above the train's origin, inside the controls box
/// (the train's box with 72 more on top).
const CT_ORIGIN: [f32; 3] = [1088.0, -1030.0, 224.0];

/// A func_tracktrain under the CT with base speed 100 and no track, so a Use sets its speed and
/// Next stops at once. The CT stands on it.
fn on_train(game: &mut Game, eng: &mut Double, spawnflags: i32) -> u16 {
    started(game, eng);
    let t = eng.create_entity().expect("a slot for the train");
    {
        let v = eng.ent_mut(t).expect("the slot");
        v.classname = "func_tracktrain".to_string();
        v.origin = [1088.0, -1030.0, 180.0];
        v.mins = [-64.0, -64.0, -8.0];
        v.maxs = [64.0, 64.0, 8.0];
        v.speed = 100.0;
        v.spawnflags = spawnflags;
    }
    assert!(crate::tracktrain::func_tracktrain_spawn(
        &mut game.state,
        eng,
        t,
        &Vec::new()
    ));
    let v = eng.ent_mut(CT).expect("the CT");
    v.origin = CT_ORIGIN;
    // It looks away from the map's hostage, so the use search finds nothing.
    v.v_angle = [0.0, 270.0, 0.0];
    v.groundentity = Some(t);
    v.flags |= FL_ONGROUND;
    t
}

/// One frame with `button` down: PreThink, then PostThink, which runs PlayerUse.
fn frame(game: &mut Game, eng: &mut Double, button: i32) {
    eng.ent_mut(CT).expect("the CT").button = button;
    // The weapon delay of the join stops ItemPostFrame, and with it PlayerUse (use_key/tests.rs).
    game.players.get_mut(&CT).expect("the CT").next_attack = 0.0;
    game.player_pre_think(eng, CT);
    game.player_post_think(eng, CT);
}

/// The bodies of the Train messages the CT got.
fn train_msgs(game: &Game, eng: &Double) -> Vec<Vec<u8>> {
    let id = game.ids.get(Msg::Train);
    eng.sent
        .iter()
        .filter(|(d, k, _)| *d == MsgDest::One(CT) && *k == id)
        .map(|(_, _, b)| b.clone())
        .collect()
}

fn speed(eng: &Double, t: u16) -> f32 {
    eng.ent(t).expect("the train").speed
}

fn holds(game: &Game) -> bool {
    game.players[&CT].on_train
}

#[test]
fn train_speed_levels_follow_the_fraction_of_the_top_speed() {
    assert_eq!(train_speed(-10.0, 100), TRAIN_BACK);
    assert_eq!(train_speed(0.9, 100), TRAIN_NEUTRAL);
    assert_eq!(train_speed(25.0, 100), TRAIN_SLOW);
    assert_eq!(train_speed(33.0, 100), TRAIN_SLOW);
    assert_eq!(train_speed(34.0, 100), TRAIN_MEDIUM);
    assert_eq!(train_speed(65.0, 100), TRAIN_MEDIUM);
    assert_eq!(train_speed(66.0, 100), TRAIN_MEDIUM);
    assert_eq!(train_speed(67.0, 100), TRAIN_FAST);
    // A zero top speed divides to infinity, which is fast.
    assert_eq!(train_speed(5.0, 0), TRAIN_FAST);
}

/// The use press takes the controls (PFLAG_ONTRAIN), plays plats/train_use1.wav at 0.8, and the
/// next UpdateClientData sends Train 1 (TRAIN_NEUTRAL; the train stands). The next PreThink sets
/// FL_ONTRAIN. A forward press starts the train at a quarter of its speed; use again lets go and
/// sends Train 0.
#[test]
fn a_use_press_on_the_train_takes_the_controls_and_a_second_lets_go() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    let t = on_train(&mut game, &mut eng, 0);
    frame(&mut game, &mut eng, 0);
    eng.sounds.clear();
    eng.sent.clear();

    frame(&mut game, &mut eng, IN_USE);
    assert!(holds(&game), "the press takes the controls");
    assert!(eng.sounds.iter().any(|s| s.0 == CT
        && s.1 == CHAN_ITEM
        && s.2 == "plats/train_use1.wav"
        && s.3 == 0.8
        && s.4 == ATTN_NORM));
    assert!(
        !eng.sounds
            .iter()
            .any(|s| s.2 == "common/wpn_denyselect.wav"),
        "PlayerUse ends at the train"
    );

    frame(&mut game, &mut eng, 0);
    assert_eq!(train_msgs(&game, &eng), vec![vec![TRAIN_NEUTRAL as u8]]);
    assert_ne!(eng.ent(CT).expect("the CT").flags & FL_ONTRAIN, 0);

    frame(&mut game, &mut eng, IN_FORWARD);
    assert_eq!(speed(&eng, t), 25.0, "the train starts");
    frame(&mut game, &mut eng, 0);
    eng.sent.clear();

    frame(&mut game, &mut eng, IN_USE);
    assert!(!holds(&game), "the second press lets go");
    frame(&mut game, &mut eng, 0);
    assert_eq!(train_msgs(&game, &eng), vec![vec![TRAIN_OFF as u8]]);
    assert_eq!(eng.ent(CT).expect("the CT").flags & FL_ONTRAIN, 0);
    assert_eq!(speed(&eng, t), 25.0, "letting go does not stop the train");
}

/// Each forward press adds a quarter of the top speed, up to all of it; each back press takes a
/// quarter off (CFuncTrackTrain::Use). Holding the key steps once: the control reads the press, not
/// the hold. The HUD level follows TrainSpeed, with TRAIN_ACTIVE set (0x80 is cut by the & 0xF of
/// the message).
#[test]
fn forward_steps_the_speed_up_and_back_steps_it_down() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    let t = on_train(&mut game, &mut eng, 0);
    frame(&mut game, &mut eng, 0);
    frame(&mut game, &mut eng, IN_USE);
    frame(&mut game, &mut eng, 0);
    eng.sent.clear();

    let mut speeds = Vec::new();
    for _ in 0..5 {
        frame(&mut game, &mut eng, IN_FORWARD);
        // Held for a second frame: no new step.
        frame(&mut game, &mut eng, IN_FORWARD);
        speeds.push(speed(&eng, t));
        frame(&mut game, &mut eng, 0);
    }
    assert_eq!(speeds, [25.0, 50.0, 75.0, 100.0, 100.0]);
    // The message clears TRAIN_NEW's 0x40 and TRAIN_ACTIVE's 0x80 with it (0xc0 & 0x80).
    assert_eq!(game.players[&CT].hud.train, TRAIN_FAST);
    assert_eq!(
        train_msgs(&game, &eng),
        [TRAIN_SLOW, TRAIN_MEDIUM, TRAIN_FAST, TRAIN_FAST, TRAIN_FAST]
            .map(|l| vec![l as u8])
            .to_vec()
    );

    let mut speeds = Vec::new();
    for _ in 0..6 {
        frame(&mut game, &mut eng, IN_BACK);
        frame(&mut game, &mut eng, 0);
        speeds.push(speed(&eng, t));
    }
    assert_eq!(speeds, [75.0, 50.0, 25.0, 0.0, -25.0, -50.0]);
    assert_eq!(train_level(&eng, t), TRAIN_BACK);
}

/// A player that leaves the ground (jumps or walks off) is on the world, not the train (Instance of
/// a null groundentity): the controls drop and Train 0 goes out. The HUD's next frames send nothing
/// more.
#[test]
fn leaving_the_ground_drops_the_controls() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    let t = on_train(&mut game, &mut eng, 0);
    frame(&mut game, &mut eng, 0);
    frame(&mut game, &mut eng, IN_USE);
    frame(&mut game, &mut eng, IN_FORWARD);
    eng.sent.clear();

    {
        let v = eng.ent_mut(CT).expect("the CT");
        v.groundentity = None;
        v.flags &= !FL_ONGROUND;
        v.velocity[2] = -300.0;
    }
    // The drop ends PreThink, so this frame does not see the fall yet.
    frame(&mut game, &mut eng, 0);
    assert!(!holds(&game));
    assert_eq!(game.players[&CT].fall_velocity, 0.0);
    frame(&mut game, &mut eng, 0);
    assert_eq!(game.players[&CT].fall_velocity, 300.0);
    frame(&mut game, &mut eng, 0);
    // The forward press's Train 2, then the drop's Train 0.
    assert_eq!(
        train_msgs(&game, &eng),
        vec![vec![TRAIN_SLOW as u8], vec![TRAIN_OFF as u8]]
    );
    assert_eq!(speed(&eng, t), 25.0);
}

/// The controls of a train with SF_TRACKTRAIN_NOCONTROL are dead: OnControls refuses the use
/// press, which goes on to the use search and finds nothing (the train has no use caps). A player
/// that holds the controls when the flag is set lets go and gets Train 0.
#[test]
fn a_train_with_dead_controls_cannot_be_held() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    let t = on_train(&mut game, &mut eng, SF_TRACKTRAIN_NOCONTROL);
    frame(&mut game, &mut eng, 0);
    eng.sounds.clear();
    frame(&mut game, &mut eng, IN_USE);
    assert!(!holds(&game));
    assert!(eng
        .sounds
        .iter()
        .any(|s| s.2 == "common/wpn_denyselect.wav"));

    eng.ent_mut(t).expect("the train").spawnflags = 0;
    frame(&mut game, &mut eng, 0);
    frame(&mut game, &mut eng, IN_USE);
    assert!(holds(&game));
    frame(&mut game, &mut eng, 0);
    eng.sent.clear();
    eng.ent_mut(t).expect("the train").spawnflags = SF_TRACKTRAIN_NOCONTROL;
    frame(&mut game, &mut eng, 0);
    assert!(!holds(&game));
    frame(&mut game, &mut eng, 0);
    assert_eq!(train_msgs(&game, &eng), vec![vec![TRAIN_OFF as u8]]);
}

/// A func_traincontrols that targets the train, with a brush model of bounds `mins`..`maxs` at the
/// train's spawn origin, after its first think (CFuncTrainControls::Find). The box comes from
/// SET_MODEL, as on a map.
fn controls(game: &mut Game, eng: &mut Double, mins: [f32; 3], maxs: [f32; 3]) -> u16 {
    let c = eng.create_entity().expect("a slot for the controls");
    let model = format!("*{c}");
    eng.brush_bounds.insert(model.clone(), (mins, maxs));
    {
        let v = eng.ent_mut(c).expect("the slot");
        v.classname = "func_traincontrols".to_string();
        v.target = "tr".to_string();
        v.origin = [1088.0, -1030.0, 180.0];
        v.model = model;
    }
    assert!(crate::tracktrain::func_traincontrols_spawn(
        &mut game.state,
        eng,
        c,
        &Vec::new()
    ));
    assert_eq!(eng.ent(c).expect("the controls").nextthink, eng.time());
    game.think(eng, c);
    c
}

/// The controls box of a func_traincontrols replaces the train's own: a CT outside it cannot
/// take the controls with the use press, and a CT inside it can. The controls entity is
/// removed once it has found its train.
#[test]
fn traincontrols_set_the_box_the_use_press_takes_the_controls_in() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    let t = on_train(&mut game, &mut eng, 0);
    eng.ent_mut(t).expect("the train").targetname = "tr".to_string();

    // The CT is 44 units above the train's origin, under this box.
    let c = controls(&mut game, &mut eng, [32.0, 32.0, 0.0], [64.0, 64.0, 80.0]);
    assert_eq!(game.state.trains[&t].control_mins, [32.0, 32.0, 0.0]);
    assert_eq!(game.state.trains[&t].control_maxs, [64.0, 64.0, 80.0]);
    assert!(
        eng.marked_for_removal(c),
        "the controls entity is marked for removal"
    );
    frame(&mut game, &mut eng, 0);
    frame(&mut game, &mut eng, IN_USE);
    assert!(!holds(&game), "the CT is off the controls");

    controls(&mut game, &mut eng, [-16.0, -16.0, 0.0], [16.0, 16.0, 60.0]);
    frame(&mut game, &mut eng, 0);
    frame(&mut game, &mut eng, IN_USE);
    assert!(holds(&game), "the CT is on the controls");
}
