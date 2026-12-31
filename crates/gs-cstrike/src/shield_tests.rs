//! Tests of the tactical shield's ownership through the game loop: the `drop` command, the
//! pickup of the dropped `weapon_shield`, the death drop, and the gamestate at spawn.

use gs_hooks::surface::{EngineApi, GameDll};

use crate::consts::{HITGROUP_SHIELD_DISABLED, HITGROUP_SHIELD_ENABLED};
use crate::double::Double;
use crate::kind::Kind;
use crate::player::shield::give_shield;
use crate::player::FL_ONGROUND;
use crate::weaponbox::pack_dead_player_items;
use crate::weaponbox_tests::spawn_ct;
use crate::weapons::inventory::give_named_item;
use crate::Game;

/// Player 1 (a CT at the spawn) owns the shield, as a buy or a spawn with the flag gives it.
fn shielded_ct(game: &mut Game, eng: &mut Double) {
    spawn_ct(game, eng);
    let player = game.players.get_mut(&1).expect("client 1");
    give_shield(
        &mut game.state,
        eng,
        &game.ids,
        &game.rules,
        1,
        player,
        true,
        &Default::default(),
    );
}

/// The one `weapon_shield` the game holds, with its entity number.
fn only_shield(game: &Game) -> u16 {
    let shields: Vec<u16> = game.state.shields.keys().copied().collect();
    assert_eq!(shields.len(), 1, "exactly one weapon_shield");
    shields[0]
}

/// `drop` with the shield in hand drops a `weapon_shield` (DropPlayerItem, then DropShield) and the
/// player no longer owns it.
#[test]
fn drop_with_the_shield_makes_a_weapon_shield() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    shielded_ct(&mut game, &mut eng);

    assert!(game.client_command(&mut eng, 1, "drop"));

    assert!(!game.players[&1].owns_shield);
    let shield = only_shield(&game);
    assert_eq!(game.state.kind(shield), Some(Kind::WeaponShield));
    assert_eq!(
        eng.ent(shield).expect("the shield").classname,
        "weapon_shield"
    );
}

/// The dropped shield waits out its owner's window (2.0 s, CWShield::Touch), then a player with no
/// primary and no shield takes it: the shield entity is removed and the player owns the shield
/// again.
#[test]
fn a_player_without_a_primary_picks_the_dropped_shield_up() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    shielded_ct(&mut game, &mut eng);
    assert!(game.client_command(&mut eng, 1, "drop"));
    let shield = only_shield(&game);
    eng.ent_mut(shield).expect("the shield").flags |= FL_ONGROUND;
    let later = eng.time() + 3.0;
    eng.set_time(later);

    game.touch(&mut eng, shield, 1);

    assert!(game.players[&1].owns_shield);
    assert!(eng.marked_for_removal(shield));
}

/// A player with a primary does not pick the dropped shield up (weapon_shield Touch:
/// `!HasPrimary`), so the shield stays on the ground.
#[test]
fn a_player_with_a_primary_does_not_pick_the_shield_up() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    shielded_ct(&mut game, &mut eng);
    assert!(game.client_command(&mut eng, 1, "drop"));
    let shield = only_shield(&game);
    eng.ent_mut(shield).expect("the shield").flags |= FL_ONGROUND;
    give_named_item(
        &mut game.state,
        &mut eng,
        &game.ids,
        &game.rules,
        &mut game.players,
        1,
        "weapon_ak47",
        &Default::default(),
    )
    .expect("the AK-47 is given");
    let later = eng.time() + 3.0;
    eng.set_time(later);

    game.touch(&mut eng, shield, 1);

    assert!(!game.players[&1].owns_shield);
    assert!(game.state.shields.contains_key(&shield));
}

/// A dead player's shield is dropped by PackDeadPlayerItems, and the player no longer owns it.
#[test]
fn a_dead_player_drops_the_shield() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    shielded_ct(&mut game, &mut eng);

    let (state, mut actors) = game.split();
    pack_dead_player_items(state, &mut actors, &mut eng, 1);

    assert!(!game.players[&1].owns_shield);
    assert_eq!(game.state.shields.len(), 1);
}

/// A player who owns the shield spawns with the shield gamestate enabled.
#[test]
fn spawn_with_the_shield_sets_the_gamestate() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    shielded_ct(&mut game, &mut eng);

    eng.ent_mut(1).expect("client 1").gamestate = HITGROUP_SHIELD_DISABLED;
    crate::player::spawn::round_respawn(
        &mut eng,
        &game.ids,
        1,
        &mut game.players,
        &mut game.state,
        &mut game.rules,
        crate::combat_of(&mut game.combat_hooks),
    );

    assert_eq!(
        eng.ent(1).expect("client 1").gamestate,
        HITGROUP_SHIELD_ENABLED
    );
}

/// With a shield, `drop` drops the shield whatever name is typed (ClientCommand's `drop`): `drop
/// weapon_usp` leaves the USP in hand and makes a weapon_shield.
#[test]
fn drop_a_named_weapon_with_the_shield_drops_the_shield() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    shielded_ct(&mut game, &mut eng);
    let usp = game.players[&1].items[2].expect("the spawn USP");

    assert!(game.client_command(&mut eng, 1, "drop weapon_usp"));

    assert!(!game.players[&1].owns_shield);
    assert_eq!(
        game.state.kind(only_shield(&game)),
        Some(Kind::WeaponShield)
    );
    assert_eq!(game.players[&1].items[2], Some(usp), "the USP stays");
    assert!(game.state.weaponboxes.is_empty());
}

/// With a shield and the C4 in hand, `drop` drops the C4 by name: a weaponbox holds it and the
/// player keeps the shield.
#[test]
fn drop_the_held_c4_with_the_shield_drops_the_c4() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    shielded_ct(&mut game, &mut eng);
    let c4 = give_named_item(
        &mut game.state,
        &mut eng,
        &game.ids,
        &game.rules,
        &mut game.players,
        1,
        "weapon_c4",
        &Default::default(),
    )
    .expect("the C4 is given");
    assert!(game.client_command(&mut eng, 1, "weapon_c4"));
    assert_eq!(game.players[&1].active, Some(c4));

    assert!(game.client_command(&mut eng, 1, "drop"));

    assert!(game.players[&1].owns_shield);
    assert!(game.state.shields.is_empty());
    assert!(game.players[&1].items.iter().all(|head| *head != Some(c4)));
    assert_eq!(game.state.weaponboxes.len(), 1);
}

/// RemoveGuns at the round restart sets every weapon_shield to remove itself 0.1 s later: once its
/// think runs, the dropped shield is gone.
#[test]
fn round_restart_removes_a_dropped_shield() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    shielded_ct(&mut game, &mut eng);
    assert!(game.client_command(&mut eng, 1, "drop"));
    let shield = only_shield(&game);
    let now = eng.time();

    crate::weaponbox::remove_guns(&mut game.state, &mut eng, &Default::default());

    let next = eng.ent(shield).expect("the shield").nextthink;
    assert_eq!(next, (f64::from(now) + 0.1) as f32);
    eng.set_time(next);
    game.think(&mut eng, shield);
    assert!(eng.marked_for_removal(shield));
}

/// UpdateClientData sets PLAYER_HOLDING_SHIELD (bit 3, value 8) in iuser3 for a player who has the
/// shield, and clears it once the shield is dropped.
#[test]
fn client_data_flags_a_shield_in_iuser3() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    shielded_ct(&mut game, &mut eng);

    assert_eq!(game.client_data(&mut eng, 1, true).iuser3 & 8, 8);
    assert!(game.client_command(&mut eng, 1, "drop"));
    assert_eq!(game.client_data(&mut eng, 1, true).iuser3 & 8, 0);
}

/// AddPlayerItem with a shield: the gamestate goes back to HITGROUP_SHIELD_ENABLED, and a heavier
/// item is not switched to while the shield is drawn.
#[test]
fn a_drawn_shield_keeps_the_active_item_on_a_pickup() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    shielded_ct(&mut game, &mut eng);
    let active = game.players[&1].active;
    game.players.get_mut(&1).expect("client 1").shield_drawn = true;
    eng.ent_mut(1).expect("client 1").gamestate = crate::consts::HITGROUP_SHIELD_DISABLED;

    let deagle = give_named_item(
        &mut game.state,
        &mut eng,
        &game.ids,
        &game.rules,
        &mut game.players,
        1,
        "weapon_deagle",
        &Default::default(),
    )
    .expect("the Deagle is given");

    assert_ne!(active, Some(deagle));
    assert_eq!(game.players[&1].active, active);
    assert_eq!(
        eng.ent(1).expect("client 1").gamestate,
        HITGROUP_SHIELD_ENABLED
    );
}
