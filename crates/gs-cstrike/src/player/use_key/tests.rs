//! Tests of the use key (CBasePlayer::PlayerUse) through the game loop: a CT presses use facing a
//! hostage and it follows, a player presses use facing a func_button and it moves, and a press with
//! nothing usable plays common/wpn_denyselect.wav (UseEmpty).

use gs_hooks::surface::{CvarRef, EngineApi, GameDll};

use crate::consts::{ATTN_NORM, CHAN_ITEM, IN_USE};
use crate::double::{Double, TraceBlock};
use crate::hostage::tests::{started, CT, HOSTAGE, HOSTAGE_2};
use crate::toggle::ToggleState;
use crate::Game;

/// The hostage of the map is at (1088, -1000, 224) (hostage/tests.rs map).
const HOSTAGE_ORIGIN: [f32; 3] = [1088.0, -1000.0, 224.0];

/// Gives `ent` its box from its origin and mins and maxs, and its absolute box, which the Double
/// does not keep (double.rs set_size).
fn link(eng: &mut Double, ent: u16) {
    let v = eng.ent_mut(ent).expect("an entity");
    v.size = [
        v.maxs[0] - v.mins[0],
        v.maxs[1] - v.mins[1],
        v.maxs[2] - v.mins[2],
    ];
    v.absmin = [
        v.origin[0] + v.mins[0],
        v.origin[1] + v.mins[1],
        v.origin[2] + v.mins[2],
    ];
    v.absmax = [
        v.origin[0] + v.maxs[0],
        v.origin[1] + v.maxs[1],
        v.origin[2] + v.maxs[2],
    ];
}

/// Puts the player `ent` at `origin` looking along `angles`.
fn place(eng: &mut Double, ent: u16, origin: [f32; 3], angles: [f32; 3]) {
    let v = eng.ent_mut(ent).expect("a player");
    v.origin = origin;
    v.v_angle = angles;
}

/// The player presses use for one frame: the button bit is down, PreThink reads the press, and
/// PostThink runs ItemPostFrame, which runs PlayerUse. The button stays held, so the next frame has
/// no press.
fn press_use(game: &mut Game, eng: &mut Double, ent: u16) {
    eng.ent_mut(ent).expect("a player").button = IN_USE;
    // The weapon delay a join leaves (m_flNextAttack, 0.75 after the round starts) stops
    // ItemPostFrame, and with it the impulse commands, so the test clears it.
    game.players.get_mut(&ent).expect("a player").next_attack = 0.0;
    game.player_pre_think(eng, ent);
    game.player_post_think(eng, ent);
}

/// A CT at (1088, -1030, 224) looks along +Y, so the hostage 30 units ahead is in its cone (dot
/// 0.87 with the view field's 0.7). The Double's sphere search reads the box, so the hostage has
/// its box set (double.rs find_entity_in_sphere).
#[test]
fn a_ct_presses_use_facing_a_hostage_and_it_follows() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    started(&mut game, &mut eng);
    // The map's other hostage stands in the same place, so it is moved out of reach.
    eng.set_origin(HOSTAGE_2, [0.0; 3]);
    link(&mut eng, HOSTAGE);
    link(&mut eng, HOSTAGE_2);
    assert_eq!(
        eng.ent(HOSTAGE).expect("the hostage").origin,
        HOSTAGE_ORIGIN
    );
    place(&mut eng, CT, [1088.0, -1030.0, 224.0], [0.0, 90.0, 0.0]);
    eng.sounds.clear();

    press_use(&mut game, &mut eng, CT);

    assert!(
        game.state.hostages[&HOSTAGE].follow,
        "the hostage follows the CT"
    );
    assert_eq!(game.state.hostages[&HOSTAGE].target, Some(CT));
    // The press plays common/wpn_select.wav on the player's CHAN_ITEM before the Use.
    assert!(
        eng.sounds.iter().any(|s| s.0 == CT
            && s.1 == CHAN_ITEM
            && s.2 == "common/wpn_select.wav"
            && s.3 == 0.4
            && s.4 == ATTN_NORM),
        "the select sound"
    );
}

/// A func_button in front of a CT (the one on the +X side) is pressed by the use key: the button is
/// impulse-usable, since its takedamage is DAMAGE_NO (CBaseButton::ObjectCaps), and its Use starts
/// it up (buttons.rs button_use).
#[test]
fn a_player_presses_use_facing_a_func_button_and_it_moves() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    started(&mut game, &mut eng);
    link(&mut eng, HOSTAGE);

    let button = eng.create_entity().expect("a slot for the button");
    {
        let v = eng.ent_mut(button).expect("the slot");
        v.classname = "func_button".to_string();
        v.origin = [1140.0, -1030.0, 224.0];
        v.angles = [0.0, -1.0, 0.0];
        v.mins = [-16.0, -16.0, -8.0];
        v.maxs = [16.0, 16.0, 8.0];
    }
    link(&mut eng, button);
    assert!(crate::buttons::func_button_spawn(
        &mut game.state,
        &mut eng,
        button,
        &[]
    ));
    assert_eq!(
        game.state.toggles.get(&button).map(|t| t.state),
        Some(ToggleState::AtBottom)
    );

    // The CT at (1088, -1030, 224) looks along +X: the button is 52 units ahead, the hostage is
    // beside it at a right angle.
    place(&mut eng, CT, [1088.0, -1030.0, 224.0], [0.0, 0.0, 0.0]);
    press_use(&mut game, &mut eng, CT);

    assert_eq!(
        game.state.toggles.get(&button).map(|t| t.state),
        Some(ToggleState::GoingUp),
        "the press moves the button"
    );
    assert!(
        !game.state.hostages[&HOSTAGE].follow,
        "the hostage beside the CT is not the one used"
    );
}

/// A CT that looks away from the hostage presses use: nothing is in its cone, so the press plays
/// common/wpn_denyselect.wav on CHAN_ITEM at 0.4 (UseEmpty).
#[test]
fn a_press_with_nothing_usable_plays_the_deny_sound() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    started(&mut game, &mut eng);
    link(&mut eng, HOSTAGE);
    place(&mut eng, CT, [1088.0, -1030.0, 224.0], [0.0, 270.0, 0.0]);
    eng.sounds.clear();

    press_use(&mut game, &mut eng, CT);

    assert!(
        eng.sounds.iter().any(|s| s.0 == CT
            && s.1 == CHAN_ITEM
            && s.2 == "common/wpn_denyselect.wav"
            && s.3 == 0.4
            && s.4 == ATTN_NORM),
        "the deny sound: {:?}",
        eng.sounds
    );
    assert!(!game.state.hostages[&HOSTAGE].follow);
}

/// Two hostages at the same angle off the view, 9/11: the best dot product is kept as a float,
/// which is under 9/11, so the second one is above it and wins.
#[test]
fn the_use_key_compares_the_dot_product_unrounded() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    started(&mut game, &mut eng);
    place(&mut eng, CT, [0.0; 3], [0.0; 3]);
    eng.ent_mut(CT).expect("the CT").view_ofs = [0.0; 3];
    for (ent, y) in [(HOSTAGE, 10.0), (HOSTAGE_2, -10.0)] {
        let v = eng.ent_mut(ent).expect("a hostage");
        v.absmin = [44.0, y - 1.0, 29.0];
        v.absmax = [46.0, y + 1.0, 31.0];
        v.size = [2.0; 3];
    }

    press_use(&mut game, &mut eng, CT);

    assert!(!game.state.hostages[&HOSTAGE].follow);
    assert!(game.state.hostages[&HOSTAGE_2].follow);
}

/// On a map with a navigation mesh and `hostage_ai_enable` the use key reaches a hostage 500
/// units away: the one at the end of the look, or the one closest to the middle of the view. A
/// hostage that is out of sight is not used.
#[test]
fn a_hostage_with_a_mind_of_its_own_hears_a_far_use() {
    let sights: [(&str, bool, bool, bool); 4] = [
        ("looked at", true, true, true),
        ("in the view", true, false, true),
        ("behind a wall", true, false, false),
        ("without its mind", false, true, true),
    ];
    for (name, ai, looked_at, seen) in sights {
        let mut game = Game::default();
        let mut eng = Double::new(40);
        started(&mut game, &mut eng);
        let nav = &mut game.state.bots.map.nav;
        let area = nav.new_flat_area([0.0; 3], [100.0, 100.0, 0.0]);
        nav.add_area(area);
        eng.cvar_set_float(CvarRef::Name("hostage_ai_enable"), f32::from(u8::from(ai)));
        eng.set_origin(HOSTAGE_2, [0.0; 3]);
        link(&mut eng, HOSTAGE);
        link(&mut eng, HOSTAGE_2);
        let yaw = if looked_at { 90.0 } else { 100.0 };
        place(&mut eng, CT, [1088.0, -1500.0, 224.0], [0.0, yaw, 0.0]);
        if looked_at {
            eng.trace_once.push(TraceBlock {
                hit: HOSTAGE,
                fraction: 0.5,
                ..TraceBlock::default()
            });
        } else if !seen {
            // The look ends in the air, and then something hides the chest, the head and the
            // knees.
            for fraction in [1.0, 0.5, 0.5, 0.5] {
                eng.trace_once.push(TraceBlock {
                    fraction,
                    ..TraceBlock::default()
                });
            }
        }

        press_use(&mut game, &mut eng, CT);

        let follows = game.state.hostages[&HOSTAGE].follow;
        assert_eq!(follows, ai && seen, "{name}");
    }
}
