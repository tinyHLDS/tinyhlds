//! Tests of the weaponbox through the game loop: the `drop` command, the pickup by touch, the
//! pack of a dead player's guns, and the removal at round restart.

use gs_hooks::surface::{CvarRef, EngineApi, GameDll, MsgDest};

use crate::double::Double;
use crate::kind::Kind;
use crate::player::usermsg::Msg;
use crate::player::{Player, Team, DEAD_DEAD, FL_ONGROUND};
use crate::weapons::inventory::give_named_item;
use crate::Game;
use crate::FL_DORMANT;

fn entity(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) {
    for (k, v) in keys {
        game.key_value(eng, ent, k, v);
    }
    game.spawn(eng, ent);
}

/// Client 1 is a CT at the spawn point, as the flashbang and HE grenade tests have it.
pub(crate) fn spawn_ct(game: &mut Game, eng: &mut Double) {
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

/// The one weaponbox the game holds, with its entity number.
fn only_box(game: &Game) -> u16 {
    let boxes: Vec<u16> = game.state.weaponboxes.keys().copied().collect();
    assert_eq!(boxes.len(), 1, "exactly one weaponbox");
    boxes[0]
}

/// The body of the first message of `msg` sent to anyone.
fn body_of(game: &Game, eng: &Double, msg: Msg) -> Option<Vec<u8>> {
    let kind = game.ids.get(msg);
    eng.sent
        .iter()
        .find(|(_, k, _)| *k == kind)
        .map(|(_, _, body)| body.clone())
}

/// Player 1 holds an AK-47 with 60 reserve rounds, the pistol and the knife from the spawn. The
/// original's `drop` calls DropPlayerItem("weapon_ak47"), which makes the box.
fn ak47_in_hand(game: &mut Game, eng: &mut Double) -> u16 {
    spawn_ct(game, eng);
    let item = give_named_item(
        &mut game.state,
        eng,
        &game.ids,
        &game.rules,
        &mut game.players,
        1,
        "weapon_ak47",
        &Default::default(),
    )
    .expect("the AK-47 is given");
    let ammo = game.state.registry.ammo_index(Some("762Nato")) as usize;
    game.players.get_mut(&1).expect("client 1").ammo[ammo] = 60;
    assert!(game.client_command(eng, 1, "weapon_ak47"));
    assert_eq!(game.players[&1].active, Some(item));
    item
}

/// Player 1 types `drop` with the AK-47 active: a weaponbox holds the gun, the player is left with
/// no primary, and the box is flung forward. With mp_ammodrop 1 a drop by hand packs no reserve,
/// and the AK-47 has no ITEM_FLAG_EXHAUSTIBLE, so the 60 rounds stay with the player.
#[test]
fn drop_makes_a_weaponbox_with_the_gun() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    let item = ak47_in_hand(&mut game, &mut eng);
    eng.sent.clear();

    assert!(game.client_command(&mut eng, 1, "drop weapon_ak47"));

    let bx = only_box(&game);
    assert_eq!(game.state.kind(bx), Some(Kind::WeaponBox));
    assert_eq!(eng.ent(bx).expect("the box").classname, "weaponbox");
    assert!(
        game.state.weapons.get(item).is_some(),
        "the gun is kept in the box"
    );
    // The velocity is v_forward * 300 + v_forward * 100; the spawn faces +Y.
    let v = eng.ent(bx).expect("the box").velocity;
    assert!(
        v[0].abs() < 1e-3 && (v[1] - 400.0).abs() < 1e-2 && v[2].abs() < 1e-3,
        "{v:?}"
    );
    // Nothing of the reserve went into the box.
    let ammo = game.state.registry.ammo_index(Some("762Nato")) as usize;
    assert_eq!(game.players[&1].ammo[ammo], 60);
    assert!(game.players[&1].items[1].is_none(), "no primary is left");
    assert_ne!(game.players[&1].active, Some(item));
}

/// A map weaponbox runs CWeaponBox::Spawn, then its non-entvars keys are KeyValue ammo names. The
/// 32nd key is accepted and the 33rd is ignored. `9MM` matches the registered `9mm`
/// case-insensitively, as CWeaponBox::GiveAmmo does, so touching the box produces its 32 rounds and
/// removes it.
#[test]
fn a_map_weaponbox_packs_case_insensitive_ammo_up_to_the_key_limit() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    spawn_ct(&mut game, &mut eng);
    let bx = eng.create_entity().expect("a weaponbox edict");
    let mut keys = vec![("classname", "weaponbox")];
    for _ in 0..crate::weapons::MAX_AMMO_SLOTS {
        keys.push(("9MM", "1"));
    }
    keys.push(("9mm", "100"));

    entity(&mut game, &mut eng, bx, &keys);

    assert_eq!(game.state.kind(bx), Some(Kind::WeaponBox));
    assert_eq!(
        eng.ent(bx).expect("weaponbox").model,
        "models/w_weaponbox.mdl"
    );
    eng.ent_mut(bx).expect("weaponbox").flags |= FL_ONGROUND;
    let ammo = game.state.registry.ammo_index(Some("9mm")) as usize;
    game.players.get_mut(&1).expect("player").ammo[ammo] = 0;

    game.touch(&mut eng, bx, 1);

    assert_eq!(game.players[&1].ammo[ammo], 32);
    assert!(eng.marked_for_removal(bx));
}

/// Dropping C4 makes its weaponbox a loose bomb. Its first BombThink a second later tells only the
/// living, non-dormant Terrorist where the box actually landed, then schedules another one.
#[test]
fn a_dropped_c4_box_repeats_its_location_to_living_terrorists() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    spawn_ct(&mut game, &mut eng);
    game.players.get_mut(&1).expect("player").team = Some(Team::Terrorist);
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
    assert!(game.state.weapons.get(c4).is_some());
    game.players.get_mut(&1).expect("player").has_c4 = true;
    game.players.insert(
        2,
        Player {
            team: Some(Team::Terrorist),
            ..Player::default()
        },
    );
    eng.ent_mut(2).expect("second player").flags |= FL_DORMANT;
    game.players.insert(
        3,
        Player {
            team: Some(Team::CounterTerrorist),
            ..Player::default()
        },
    );
    game.players.insert(
        4,
        Player {
            team: Some(Team::Terrorist),
            ..Player::default()
        },
    );
    eng.ent_mut(4).expect("dead Terrorist").deadflag = DEAD_DEAD as u8;

    assert!(game.client_command(&mut eng, 1, "drop weapon_c4"));
    let bx = only_box(&game);
    let origin = eng.ent(bx).expect("C4 box").origin;
    let due = eng.ent(bx).expect("C4 box").nextthink;
    assert_eq!(due, eng.time() + 1.0);
    eng.sent.clear();
    eng.set_time(due);

    game.think(&mut eng, bx);

    let mut body = Vec::new();
    for axis in origin {
        body.extend_from_slice(&crate::decal::coord(axis));
    }
    body.push(crate::weapons::c4::BOMB_FLAG_DROPPED);
    assert_eq!(
        eng.sent,
        vec![(MsgDest::One(1), game.ids.get(Msg::BombDrop), body)]
    );
    assert_eq!(eng.ent(bx).expect("C4 box").nextthink, due + 1.0);
}

/// Player 2 touches the box on the ground: it takes the AK-47, the WeapPickup message goes out, and
/// the box is marked for removal. The box has no reserve (see the drop test), so no ammo is handed
/// over from it (the bRemove dole-out of Touch).
#[test]
fn touching_the_box_on_the_ground_gives_the_gun() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    let item = ak47_in_hand(&mut game, &mut eng);
    assert!(game.client_command(&mut eng, 1, "drop weapon_ak47"));
    let bx = only_box(&game);
    eng.ent_mut(bx).expect("the box").flags |= FL_ONGROUND;
    eng.sent.clear();

    game.touch(&mut eng, bx, 1);

    // Only client 1 is spawned here, so the toucher is the dropper, who has no primary left and
    // takes the gun back (the slot check of Touch).
    assert!(
        body_of(&game, &eng, Msg::WeapPickup).is_some(),
        "WeapPickup is sent"
    );
    assert_eq!(game.players[&1].items[1], Some(item));
    assert!(
        game.state.weaponboxes.contains_key(&bx),
        "the box stays until the engine free pass"
    );
    assert!(eng.marked_for_removal(bx));
}

/// A player who already holds a primary touches the box: the primary slot is taken, so the box
/// keeps the gun (the original leaves bRemove false), and no ammo is given.
#[test]
fn a_player_with_a_primary_does_not_take_the_gun() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    ak47_in_hand(&mut game, &mut eng);
    assert!(game.client_command(&mut eng, 1, "drop weapon_ak47"));
    let bx = only_box(&game);
    eng.ent_mut(bx).expect("the box").flags |= FL_ONGROUND;
    // Player 1 still holds a primary of its own: give it an M3 in the primary slot.
    let m3 = give_named_item(
        &mut game.state,
        &mut eng,
        &game.ids,
        &game.rules,
        &mut game.players,
        1,
        "weapon_m3",
        &Default::default(),
    )
    .expect("the M3 is given");
    assert_eq!(game.players[&1].items[1], Some(m3));
    eng.sent.clear();

    game.touch(&mut eng, bx, 1);

    assert_eq!(
        game.players[&1].items[1],
        Some(m3),
        "the primary slot is unchanged"
    );
    assert!(game.state.weaponboxes.contains_key(&bx), "the box stays");
    assert!(body_of(&game, &eng, Msg::WeapPickup).is_none());
    assert!(body_of(&game, &eng, Msg::AmmoPickup).is_none());
}

/// `drop` with the knife is refused: CanDrop is FALSE for the knife, so no box is made and the
/// knife stays in the player's hand.
#[test]
fn drop_refuses_the_knife() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    spawn_ct(&mut game, &mut eng);
    let knife = game.players[&1].items[3].expect("the spawn gives a knife");
    assert!(game.client_command(&mut eng, 1, "weapon_knife"));
    assert_eq!(game.players[&1].active, Some(knife));
    eng.sent.clear();

    assert!(game.client_command(&mut eng, 1, "drop weapon_knife"));

    assert!(game.state.weaponboxes.is_empty(), "no box is made");
    assert_eq!(
        game.players[&1].active,
        Some(knife),
        "the knife stays in hand"
    );
    assert!(game.state.weapons.get(knife).is_some());
}

/// A dead player with an AK-47 and two flashbangs: PackDeadPlayerItems packs only the gun, the best
/// primary or pistol, into one box. The grenades are not packed in CS (GR_PLR_DROP_GUN_ACTIVE, and
/// the flashbang's CanDrop is FALSE). The test calls the pack directly, which is the step
/// PlayerDeathThink makes.
#[test]
fn a_dead_player_packs_the_gun_and_not_the_flashbangs() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    let gun = ak47_in_hand(&mut game, &mut eng);
    let flash = give_named_item(
        &mut game.state,
        &mut eng,
        &game.ids,
        &game.rules,
        &mut game.players,
        1,
        "weapon_flashbang",
        &Default::default(),
    )
    .expect("the flashbang is given");
    eng.sent.clear();

    let (state, mut actors) = game.split();
    crate::weaponbox::pack_dead_player_items(state, &mut actors, &mut eng, 1);

    let bx = only_box(&game);
    assert!(game.state.weapons.get(gun).is_some());
    assert!(
        game.state.weapons.get(flash).is_some(),
        "the flashbang is still a weapon"
    );
    assert!(
        game.players[&1].items.iter().all(Option::is_none),
        "the player holds nothing"
    );
    assert_eq!(eng.ent(bx).expect("the box").classname, "weaponbox");
}

/// Round restart removes the weaponboxes: RemoveGuns runs from CleanUpMap, and the box and its guns go. The test calls RemoveGuns directly.
#[test]
fn round_restart_removes_the_weaponboxes() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    ak47_in_hand(&mut game, &mut eng);
    assert!(game.client_command(&mut eng, 1, "drop weapon_ak47"));
    let bx = only_box(&game);
    eng.removed.clear();

    crate::weaponbox::remove_guns(&mut game.state, &mut eng, &Default::default());

    assert!(game.state.weaponboxes.contains_key(&bx));
    assert!(eng.marked_for_removal(bx));
}

/// RemovePlayerItem of the active item resets the speed while the item is still active, so the
/// player keeps the item's own speed (the game-fix block).
#[test]
fn removing_the_active_item_resets_the_speed_to_the_item_speed() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    let item = ak47_in_hand(&mut game, &mut eng);
    game.rules.freeze_period = false;
    eng.ent_mut(1).expect("client 1").maxspeed = 5.0;
    let player = game.players.get_mut(&1).expect("client 1");

    assert!(crate::weapons::inventory::remove_player_item(
        &mut game.state,
        &mut eng,
        &game.rules,
        1,
        player,
        item,
        &Default::default()
    ));

    assert_eq!(eng.ent(1).expect("client 1").maxspeed, 221.0);
    assert_eq!(game.players[&1].active, None);
}

/// Gives player 1 `classname`.
fn give(game: &mut Game, eng: &mut Double, classname: &str) -> u16 {
    give_named_item(
        &mut game.state,
        eng,
        &game.ids,
        &game.rules,
        &mut game.players,
        1,
        classname,
        &Default::default(),
    )
    .expect("the item is given")
}

fn set(eng: &mut Double, cvar: &str, value: f32) {
    eng.cvar_set_float(CvarRef::Name(cvar), value);
}

fn ammo(game: &Game, name: &str) -> i32 {
    game.players[&1].ammo[game.state.registry.ammo_index(Some(name)) as usize]
}

fn set_ammo(game: &mut Game, name: &str, count: i32) {
    let index = game.state.registry.ammo_index(Some(name)) as usize;
    game.players.get_mut(&1).expect("client 1").ammo[index] = count;
}

/// Player 1 holds an AK-47 with 60 rounds, a Glock, an HE grenade, two flashbangs and a smoke
/// grenade, runs at 100 units a second and looks along +Y.
fn fully_armed() -> (Game, Double) {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    ak47_in_hand(&mut game, &mut eng);
    for grenade in [
        "weapon_hegrenade",
        "weapon_flashbang",
        "weapon_smokegrenade",
    ] {
        give(&mut game, &mut eng, grenade);
    }
    set_ammo(&mut game, "Flashbang", 2);
    let v = eng.ent_mut(1).expect("client 1");
    (v.velocity, v.angles) = ([0.0, 100.0, 0.0], [10.0, 90.0, 0.0]);
    eng.sounds.clear();
    (game, eng)
}

/// The model, origin, velocity and yaw of each box, in the order the boxes were made.
fn boxes(game: &Game, eng: &Double) -> Vec<(String, [f32; 3], [f32; 3], f32)> {
    let boxes = game.state.weaponboxes.keys();
    boxes
        .map(|&ent| {
            let v = eng.ent(ent).expect("the box");
            assert_eq!(
                (v.angles[0], v.angles[2]),
                (0.0, 0.0),
                "a box does not tilt"
            );
            (v.model.clone(), v.origin, v.velocity, v.angles[1])
        })
        .collect()
}

fn models(game: &Game, eng: &Double) -> Vec<String> {
    boxes(game, eng).into_iter().map(|b| b.0).collect()
}

fn die(game: &mut Game, eng: &mut Double) {
    let (state, mut actors) = game.split();
    crate::weaponbox::pack_dead_player_items(state, &mut actors, eng, 1);
}

/// Puts the box on the ground and has player 1 touch it.
fn take(game: &mut Game, eng: &mut Double, bx: u16) {
    eng.ent_mut(bx).expect("the box").flags |= FL_ONGROUND;
    eng.sounds.clear();
    game.touch(eng, bx, 1);
}

fn heard(eng: &Double, sample: &str) -> usize {
    eng.sounds.iter().filter(|s| s.2 == sample).count()
}

const AK47: &str = "models/w_ak47.mdl";
const GLOCK: &str = "models/w_glock18.mdl";
const HE: &str = "models/w_hegrenade.mdl";
const FLASH: &str = "models/w_flashbang.mdl";
const SMOKE: &str = "models/w_smokegrenade.mdl";

/// mp_weapondrop (DeadPlayerWeapons): 0 nothing, 1 the best gun, 2 the gun in hand, 3 all of them,
/// each thrown a fifth faster than the one before.
#[test]
fn mp_weapondrop_chooses_the_guns_of_a_dead_player() {
    for (drop, hand, expected) in [
        (0.0, "weapon_glock18", vec![]),
        (1.0, "weapon_glock18", vec![(AK47, 75.0)]),
        (2.0, "weapon_glock18", vec![(GLOCK, 75.0)]),
        (2.0, "weapon_knife", vec![]),
        (3.0, "weapon_glock18", vec![(AK47, 75.0), (GLOCK, 90.0)]),
    ] {
        let (mut game, mut eng) = fully_armed();
        set(&mut eng, "mp_weapondrop", drop);
        assert!(game.client_command(&mut eng, 1, hand));
        let held = game.players[&1].active.and_then(|item| eng.ent(item));
        assert_eq!(held.expect("an active item").classname, hand);

        die(&mut game, &mut eng);

        let made = boxes(&game, &eng);
        let made: Vec<_> = made.iter().map(|b| (b.0.as_str(), b.2[1])).collect();
        assert_eq!(made, expected, "mp_weapondrop {drop} with {hand}");
        assert!(game.players[&1].items.iter().all(Option::is_none));
    }
}

/// mp_nadedrops (PackDeadPlayerItems): 1 one grenade, 2 every kind. HE and smoke lie 14 units to
/// the sides, and the yaw in degrees goes into the cosine as it is.
#[test]
fn mp_nadedrops_packs_the_grenades_of_a_dead_player() {
    for (drop, expected) in [
        (1.0, vec![SMOKE, AK47]),
        (2.0, vec![SMOKE, FLASH, HE, AK47]),
    ] {
        let (mut game, mut eng) = fully_armed();
        set(&mut eng, "mp_nadedrops", drop);
        die(&mut game, &mut eng);
        assert_eq!(models(&game, &eng), expected, "mp_nadedrops {drop}");
        let at = eng.ent(1).expect("client 1").origin;
        let (sin, cos) = (90.0f64.sin(), 90.0f64.cos());
        for (model, origin, velocity, yaw) in boxes(&game, &eng) {
            let offset = match model.as_str() {
                HE => 14.0,
                SMOKE => -14.0,
                _ => 0.0,
            };
            assert!((f64::from(origin[0] - at[0]) - cos * offset).abs() < 1e-3);
            assert!((f64::from(origin[1] - at[1]) - sin * offset).abs() < 1e-3);
            assert_eq!(velocity, [0.0, 75.0, 0.0]);
            assert_eq!(yaw, if model == AK47 { 90.0 } else { 135.0 });
        }
    }
}

/// With mp_weapondrop 2 the grenades still come, and a grenade with a pulled pin does not.
#[test]
fn the_gun_in_hand_and_the_grenades_drop_together() {
    let (mut game, mut eng) = fully_armed();
    set(&mut eng, "mp_weapondrop", 2.0);
    set(&mut eng, "mp_nadedrops", 2.0);
    let smoke = game.players[&1].items[4].expect("the smoke grenade");
    game.state.weapons.get_mut(smoke).expect("row").start_throw = 1.0;
    die(&mut game, &mut eng);
    assert_eq!(models(&game, &eng), [FLASH, HE, AK47]);
}

/// mp_ammodrop (DeadPlayerAmmo): the rounds of a dead player go into the box, or nowhere at 0.
#[test]
fn mp_ammodrop_packs_the_rounds_of_a_dead_player() {
    for (drop, rounds) in [(0.0, 0), (1.0, 60)] {
        let (mut game, mut eng) = fully_armed();
        set(&mut eng, "mp_ammodrop", drop);
        die(&mut game, &mut eng);
        assert_eq!(ammo(&game, "762Nato"), 0);
        let bx = only_box(&game);
        take(&mut game, &mut eng, bx);
        assert_eq!(ammo(&game, "762Nato"), rounds, "mp_ammodrop {drop}");
    }
}

/// At mp_ammodrop 2 the rounds go with a gun that a living player drops, and come back with it.
#[test]
fn mp_ammodrop_2_packs_the_rounds_of_a_dropped_gun() {
    let (mut game, mut eng) = fully_armed();
    set(&mut eng, "mp_ammodrop", 2.0);
    assert!(game.client_command(&mut eng, 1, "drop weapon_ak47"));
    assert_eq!(ammo(&game, "762Nato"), 0);
    let bx = only_box(&game);
    take(&mut game, &mut eng, bx);
    assert_eq!(ammo(&game, "762Nato"), 60);
}

/// A dead player's HE grenade goes to the toucher as the same entity. An unarmed player takes it in
/// hand, although its ammo comes after it.
#[test]
fn a_grenade_of_a_box_is_taken_and_comes_into_an_empty_hand() {
    let (mut game, mut eng) = fully_armed();
    set(&mut eng, "mp_nadedrops", 2.0);
    let grenade = game.players[&1].items[4]
        .and_then(|smoke| game.state.weapons.get(smoke)?.next)
        .and_then(|flash| game.state.weapons.get(flash)?.next)
        .expect("the HE grenade");
    die(&mut game, &mut eng);
    let bx = *game.state.weaponboxes.keys().nth(2).expect("the HE box");
    take(&mut game, &mut eng, bx);
    assert_eq!(game.players[&1].items[4], Some(grenade));
    assert_eq!(game.players[&1].active, Some(grenade));
    assert_eq!(ammo(&game, "HEGrenade"), 1);
    assert_eq!(heard(&eng, "items/gunpickup2.wav"), 1);
    assert!(eng.marked_for_removal(bx));
}

/// A player with one flashbang takes one of a box with two. The box keeps the other until he has
/// room, and then it goes (GiveAmmoToPlayer).
#[test]
fn a_box_of_flashbangs_fills_the_pocket_and_keeps_the_rest() {
    let (mut game, mut eng) = fully_armed();
    set(&mut eng, "mp_nadedrops", 2.0);
    die(&mut game, &mut eng);
    let bx = *game.state.weaponboxes.keys().nth(1).expect("the flash box");
    give(&mut game, &mut eng, "weapon_flashbang");
    assert_eq!(ammo(&game, "Flashbang"), 1);

    for left in [true, false] {
        take(&mut game, &mut eng, bx);
        assert_eq!(ammo(&game, "Flashbang"), 2);
        assert_eq!(heard(&eng, "items/9mmclip1.wav"), 1);
        assert_eq!(heard(&eng, "items/gunpickup2.wav"), 0);
        assert_eq!(eng.marked_for_removal(bx), !left);
        set_ammo(&mut game, "Flashbang", 1);
    }
}

/// A box with more flashbangs than fit gives a copy of the grenade and fills the pocket. The
/// grenade stays in the box with the rest (GiveCopyItem).
#[test]
fn a_box_with_more_than_fits_gives_a_copy() {
    let (mut game, mut eng) = fully_armed();
    set(&mut eng, "mp_nadedrops", 2.0);
    set_ammo(&mut game, "Flashbang", 5);
    die(&mut game, &mut eng);
    let bx = *game.state.weaponboxes.keys().nth(1).expect("the flash box");
    take(&mut game, &mut eng, bx);
    let copy = game.players[&1].items[4].expect("a flashbang");
    assert_eq!(
        eng.ent(copy).expect("the copy").classname,
        "weapon_flashbang"
    );
    assert_eq!(eng.ent(copy).expect("the copy").owner, Some(1));
    assert_eq!(ammo(&game, "Flashbang"), 2);
    assert!(!eng.marked_for_removal(bx), "the box still has three");

    set_ammo(&mut game, "Flashbang", 0);
    take(&mut game, &mut eng, bx);
    assert!(!eng.marked_for_removal(bx), "the box still has one");
}

/// Boxes and shields go after mp_item_staytime (GetItemKillDelay).
#[test]
fn mp_item_staytime_removes_boxes_and_shields() {
    let (mut game, mut eng) = fully_armed();
    set(&mut eng, "mp_item_staytime", 12.0);
    eng.set_time(5.0);
    assert!(game.client_command(&mut eng, 1, "drop weapon_ak47"));
    let bx = only_box(&game);
    assert_eq!(eng.ent(bx).expect("the box").nextthink, 17.0);
    let shield =
        crate::shield::create_dropped(&mut game.state, &mut eng, 1, [0.0; 3], [0.0; 3], [0.0; 3])
            .expect("the shield");
    assert_eq!(eng.ent(shield).expect("the shield").nextthink, 17.0);
}

/// DropPrimary drops every primary (ForEachItem).
#[test]
fn every_primary_is_dropped() {
    let (mut game, mut eng) = fully_armed();
    give(&mut game, &mut eng, "weapon_m3");
    crate::weaponbox::drop_primary(
        &mut game.state,
        &mut eng,
        &game.ids,
        &mut game.rules,
        &mut game.players,
        1,
        &Default::default(),
    );
    assert_eq!(models(&game, &eng), ["models/w_m3.mdl", AK47]);
    assert!(!game.players[&1].has_primary);
}

/// A player takes a cycler_weapon by touch and holds it as a weapon: Deploy shows the map's model,
/// the attacks play the entity's sequences, Holster only delays the next attack.
#[test]
fn a_cycler_weapon_is_taken_deployed_fired_and_holstered() {
    const MODEL: &str = "models/w_cycler_test.mdl";
    let mut game = Game::default();
    let mut eng = Double::new(64);
    eng.studio.insert(
        MODEL.to_string(),
        std::sync::Arc::new(crate::cycler::tests::two_sequence_model()),
    );
    spawn_ct(&mut game, &mut eng);
    let gun = eng.create_entity().expect("an edict");
    entity(
        &mut game,
        &mut eng,
        gun,
        &[("classname", "cycler_weapon"), ("model", MODEL)],
    );
    let pistol = game.players[&1].active.expect("a pistol in hand");

    eng.set_time(10.0);
    eng.sounds.clear();
    game.touch(&mut eng, gun, 1);
    assert_eq!(heard(&eng, "items/gunpickup2.wav"), 1);
    assert!(game.players[&1].has_primary, "it takes the primary slot");
    assert_eq!(game.players[&1].items[1], Some(gun));
    assert_eq!(
        game.players[&1].active,
        Some(pistol),
        "weight 0 wins no switch"
    );
    game.touch(&mut eng, gun, 1);
    assert_eq!(heard(&eng, "items/gunpickup2.wav"), 1, "it is taken once");

    let (state, actors) = game.split();
    let player = actors.players.get_mut(&1).expect("player");
    assert!(crate::weapons::inventory::switch_weapon(
        state,
        &mut eng,
        actors.rules,
        1,
        player,
        gun,
        actors.hooks,
    ));
    assert_eq!(eng.ent(1).expect("player").viewmodel, MODEL);
    assert_eq!(game.players[&1].next_attack, 1.0);

    let anims = |eng: &Double| -> Vec<u8> {
        eng.sent
            .iter()
            .filter(|(_, kind, _)| *kind == crate::consts::SVC_WEAPONANIM)
            .map(|(_, _, body)| body[0])
            .collect()
    };
    let fire = |game: &mut Game, eng: &mut Double, button: i32| {
        game.players.get_mut(&1).expect("player").next_attack = 0.0;
        eng.sent.clear();
        eng.ent_mut(1).expect("player").button = button;
        game.player_post_think(eng, 1);
        eng.ent_mut(1).expect("player").button = 0;
        anims(eng)
    };
    assert_eq!(fire(&mut game, &mut eng, crate::consts::IN_ATTACK2), [1]);
    assert_eq!(eng.ent(gun).expect("the cycler").sequence, 1);
    assert_eq!(eng.ent(gun).expect("the cycler").modelindex, 0);
    assert_eq!(
        fire(&mut game, &mut eng, crate::consts::IN_ATTACK2),
        [] as [u8; 0],
        "the timer is absolute and nothing counts it down"
    );
    // The primary attack waits for the freeze time, as every weapon's does.
    game.rules.freeze_period = false;
    game.players.get_mut(&1).expect("player").can_shoot = true;
    assert_eq!(fire(&mut game, &mut eng, crate::consts::IN_ATTACK), [1]);

    let (state, actors) = game.split();
    let player = actors.players.get_mut(&1).expect("player");
    assert!(crate::weapons::inventory::switch_weapon(
        state,
        &mut eng,
        actors.rules,
        1,
        player,
        pistol,
        actors.hooks,
    ));
    assert_eq!(game.players[&1].items[1], Some(gun), "still held");
}
