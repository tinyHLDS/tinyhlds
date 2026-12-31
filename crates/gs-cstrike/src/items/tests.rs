use crate::consts::FL_ONGROUND;
use gs_hooks::surface::GameDll;

use super::*;
use crate::armoury::tests::{body_of, entity, two_players};
use crate::double::Double;
use crate::player::{ArmorType, Team};
use crate::Game;

/// The floor the test items stand on: DROP_TO_FLOOR removes an item with nothing under it.
const FLOOR: ([f32; 3], [f32; 3]) = ([1800.0, -200.0, -10.0], [2200.0, 200.0, 0.0]);

/// A map item of class `class` with `extra` keys, in a fresh edict above the floor.
fn item(game: &mut Game, eng: &mut Double, class: &str, extra: &[(&str, &str)]) -> u16 {
    if !eng.walls.contains(&FLOOR) {
        eng.walls.push(FLOOR);
    }
    let ent = eng.create_entity().expect("a free edict");
    // The engine's ED_ParseEdict sets the classname (spawn.rs); the double does not.
    eng.ent_mut(ent).expect("the edict").classname = class.to_string();
    let mut keys = vec![("classname", class), ("origin", "2000 0 64")];
    keys.extend_from_slice(extra);
    entity(game, eng, ent, &keys);
    ent
}

fn sound_of<'a>(
    eng: &'a Double,
    sample: &str,
) -> Option<&'a (u16, i32, String, f32, f32, i32, i32)> {
    eng.sounds.iter().find(|s| s.2 == sample)
}

fn with_name(name: &str) -> Vec<u8> {
    let mut body = name.as_bytes().to_vec();
    body.push(0);
    body
}

/// Pins CItem::Spawn and DROP_TO_FLOOR: the item falls onto the floor under it, and an item with no
/// floor under it is removed.
#[test]
fn an_item_drops_to_the_floor_or_is_removed_with_none() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    let kevlar = item(&mut game, &mut eng, "item_kevlar", &[]);
    assert_eq!(game.state.kind(kevlar), Some(Kind::Item));
    let v = eng.ent(kevlar).expect("the kevlar");
    assert_eq!(v.origin, [2000.0, 0.0, 0.0]);
    assert_ne!(v.flags & FL_ONGROUND, 0);
    assert_eq!((v.movetype, v.solid), (MOVETYPE_TOSS, SOLID_TRIGGER));
    assert_eq!(v.model, "models/w_kevlar.mdl");

    let ent = eng.create_entity().expect("a free edict");
    entity(
        &mut game,
        &mut eng,
        ent,
        &[("classname", "item_battery"), ("origin", "0 3000 64")],
    );
    assert_eq!(game.state.kind(ent), None);
    assert!(!game.state.items.contains_key(&ent));
}

/// Pins CItemKevlar::MyTouch and CItemAssaultSuit::MyTouch: 100 armor, the ammopickup2 sound,
/// ItemPickup with the classname and ArmorType 0 for kevlar and 1 for the suit. A player with a
/// vest and 100 armor does not take a second kevlar.
#[test]
fn kevlar_and_the_assault_suit_give_armor_and_messages() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    let kevlar = item(&mut game, &mut eng, "item_kevlar", &[]);
    eng.sent.clear();
    eng.sounds.clear();

    game.touch(&mut eng, kevlar, 1);

    assert_eq!(eng.ent(1).expect("player 1").armorvalue, 100.0);
    assert_eq!(
        body_of(&game, &eng, Msg::ItemPickup),
        Some(with_name("item_kevlar"))
    );
    assert_eq!(body_of(&game, &eng, Msg::ArmorType), Some(vec![0]));
    let s = sound_of(&eng, "items/ammopickup2.wav").expect("the pickup sound");
    assert_eq!((s.0, s.1), (1, CHAN_ITEM));

    let suit = item(&mut game, &mut eng, "item_assaultsuit", &[]);
    eng.sent.clear();
    game.touch(&mut eng, suit, 2);
    assert_eq!(eng.ent(2).expect("player 2").armorvalue, 100.0);
    assert_eq!(
        body_of(&game, &eng, Msg::ItemPickup),
        Some(with_name("item_assaultsuit"))
    );
    assert_eq!(body_of(&game, &eng, Msg::ArmorType), Some(vec![1]));

    let second = item(&mut game, &mut eng, "item_kevlar", &[]);
    eng.sent.clear();
    game.touch(&mut eng, second, 1);
    assert!(body_of(&game, &eng, Msg::ItemPickup).is_none());
    assert_eq!(eng.ent(second).expect("the kevlar").effects & EF_NODRAW, 0);
    assert!(game.state.items[&second].touch);
}

/// A worn helmet stays with a new vest, which the ArmorType message says; the suit is refused only
/// to a player who wears the helmet at 100 armor.
#[test]
fn armor_is_refused_at_full_and_a_vest_keeps_the_helmet() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    let suit = item(&mut game, &mut eng, "item_assaultsuit", &[]);
    game.players.get_mut(&1).expect("player 1").kevlar = ArmorType::VestHelm;
    eng.ent_mut(1).expect("player 1").armorvalue = 100.0;
    eng.sent.clear();
    game.touch(&mut eng, suit, 1);
    assert!(body_of(&game, &eng, Msg::ItemPickup).is_none());

    let kevlar = item(&mut game, &mut eng, "item_kevlar", &[]);
    eng.ent_mut(1).expect("player 1").armorvalue = 40.0;
    game.touch(&mut eng, kevlar, 1);
    assert_eq!(body_of(&game, &eng, Msg::ArmorType), Some(vec![1]));
    assert_eq!(game.players[&1].kevlar, ArmorType::VestHelm);
    assert_eq!(eng.ent(1).expect("player 1").armorvalue, 100.0);

    // A vest at 100 armor still takes the helmet.
    game.players.get_mut(&1).expect("player 1").kevlar = ArmorType::Vest;
    game.touch(&mut eng, suit, 1);
    assert_eq!(game.players[&1].kevlar, ArmorType::VestHelm);
}

/// A battery with an `armorvalue` key gives that much, and it makes a vest of no armor.
#[test]
fn a_battery_gives_the_maps_armor_and_a_vest() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    let battery = item(&mut game, &mut eng, "item_battery", &[("armorvalue", "40")]);
    eng.ent_mut(1).expect("player 1").weapons |= WEAPON_SUIT_BIT;
    game.touch(&mut eng, battery, 1);
    assert_eq!(eng.ent(1).expect("player 1").armorvalue, 40.0);
    assert_eq!(game.players[&1].kevlar, ArmorType::Vest);
}

/// Mp_item_respawn_time is the time a taken item is away.
#[test]
fn a_taken_item_respawns_after_mp_item_respawn_time() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    eng.cvar_set_float(CvarRef::Name("mp_item_respawn_time"), 5.0);
    eng.set_time(10.0);
    let kevlar = item(&mut game, &mut eng, "item_kevlar", &[]);
    game.touch(&mut eng, kevlar, 1);
    assert_eq!(eng.ent(kevlar).expect("the kevlar").nextthink, 15.0);
}

/// Pins CItemBattery::MyTouch: 15 armor capped at 100 for a player with the suit, the gunpickup2
/// sound and ItemPickup. A player at 100 armor, or with no suit, does not take it, and the battery
/// stays.
#[test]
fn a_battery_gives_15_armor_and_is_refused_at_full_armor() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    let battery = item(&mut game, &mut eng, "item_battery", &[]);
    eng.ent_mut(1).expect("player 1").weapons |= WEAPON_SUIT_BIT;
    eng.ent_mut(1).expect("player 1").armorvalue = 90.0;
    eng.sent.clear();
    eng.sounds.clear();

    game.touch(&mut eng, battery, 1);

    assert_eq!(eng.ent(1).expect("player 1").armorvalue, 100.0);
    assert_eq!(
        body_of(&game, &eng, Msg::ItemPickup),
        Some(with_name("item_battery"))
    );
    let s = sound_of(&eng, "items/gunpickup2.wav").expect("the pickup sound");
    assert_eq!((s.0, s.1), (1, CHAN_ITEM));

    let full = item(&mut game, &mut eng, "item_battery", &[]);
    eng.sent.clear();
    game.touch(&mut eng, full, 1);
    assert!(body_of(&game, &eng, Msg::ItemPickup).is_none());
    assert_eq!(eng.ent(full).expect("the battery").effects & EF_NODRAW, 0);
    assert!(game.state.items[&full].touch);

    eng.ent_mut(2).expect("player 2").weapons &= !WEAPON_SUIT_BIT;
    game.touch(&mut eng, full, 2);
    assert_eq!(eng.ent(2).expect("player 2").armorvalue, 0.0);
    assert!(body_of(&game, &eng, Msg::ItemPickup).is_none());
}

/// Pins CHealthKit::MyTouch: 15 health through TakeHealth, ItemPickup and smallmedkit1 on the
/// player. A player at full health does not take it.
#[test]
fn a_healthkit_heals_15_and_is_refused_at_full_health() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    let kit = item(&mut game, &mut eng, "item_healthkit", &[]);
    eng.ent_mut(1).expect("player 1").health = 50.0;
    eng.sent.clear();
    eng.sounds.clear();

    game.touch(&mut eng, kit, 1);

    assert_eq!(eng.ent(1).expect("player 1").health, 65.0);
    assert_eq!(
        body_of(&game, &eng, Msg::ItemPickup),
        Some(with_name("item_healthkit"))
    );
    let s = sound_of(&eng, "items/smallmedkit1.wav").expect("the medkit sound");
    assert_eq!((s.0, s.1), (1, CHAN_ITEM));

    let full = item(&mut game, &mut eng, "item_healthkit", &[]);
    eng.sent.clear();
    game.touch(&mut eng, full, 2);
    assert_eq!(eng.ent(2).expect("player 2").health, 100.0);
    assert!(body_of(&game, &eng, Msg::ItemPickup).is_none());
}

/// A kit with a `health` key heals that much.
#[test]
fn a_healthkit_heals_what_the_map_gives_it() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    let kit = item(&mut game, &mut eng, "item_healthkit", &[("health", "40")]);
    eng.ent_mut(1).expect("player 1").health = 50.0;
    game.touch(&mut eng, kit, 1);
    assert_eq!(eng.ent(1).expect("player 1").health, 90.0);
}

/// Pins the multiplayer respawn of a taken item, CItem::Respawn and Materialize with the default
/// mp_item_respawn_time: the item hides at once with no touch, and 30 seconds later it shows with
/// the suitchargeok1 sound at pitch 150 and a muzzle flash, and can be taken again. With
/// SF_NORESPAWN it is removed instead.
#[test]
fn a_taken_item_respawns_after_30_seconds() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    eng.set_time(10.0);
    let kit = item(&mut game, &mut eng, "item_healthkit", &[]);
    eng.ent_mut(1).expect("player 1").health = 50.0;

    game.touch(&mut eng, kit, 1);

    let v = eng.ent(kit).expect("the kit stays");
    assert_ne!(v.effects & EF_NODRAW, 0);
    assert_eq!(v.nextthink, 40.0);
    assert!(!game.state.items[&kit].touch);
    // No touch: a second player takes nothing.
    eng.ent_mut(2).expect("player 2").health = 50.0;
    game.touch(&mut eng, kit, 2);
    assert_eq!(eng.ent(2).expect("player 2").health, 50.0);

    eng.set_time(40.0);
    eng.sounds.clear();
    game.think(&mut eng, kit);

    let s = sound_of(&eng, "items/suitchargeok1.wav").expect("the respawn sound");
    assert_eq!(
        (s.0, s.1, s.3, s.4, s.5, s.6),
        (kit, CHAN_WEAPON, VOL_NORM, ATTN_NORM, 0, 150)
    );
    let v = eng.ent(kit).expect("the kit");
    assert_eq!(v.effects & EF_NODRAW, 0);
    assert_ne!(v.effects & EF_MUZZLEFLASH, 0);
    game.touch(&mut eng, kit, 2);
    assert_eq!(eng.ent(2).expect("player 2").health, 65.0);

    let once = item(
        &mut game,
        &mut eng,
        "item_kevlar",
        &[("spawnflags", "1073741824")],
    );
    game.touch(&mut eng, once, 1);
    assert!(eng.marked_for_removal(once));
}

/// Pins CWorldItem::Spawn: type 44 makes an item_battery at its place with its targetname, and the
/// world_items itself is freed.
#[test]
fn world_items_makes_its_item_and_frees_itself() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    eng.walls.push(FLOOR);
    let ent = eng.create_entity().expect("a free edict");
    for (k, v) in [
        ("classname", "world_items"),
        ("type", "44"),
        ("origin", "2000 0 64"),
        ("targetname", "cell"),
    ] {
        game.key_value(&mut eng, ent, k, v);
    }
    assert!(!game.spawn(&mut eng, ent));

    let battery = (1..64u16)
        .find(|&e| game.state.kind(e) == Some(Kind::Item))
        .expect("the battery");
    let v = eng.ent(battery).expect("the battery");
    assert_eq!(v.classname, "item_battery");
    assert_eq!(v.targetname, "cell");
    assert_eq!(game.state.items[&battery].class, ItemClass::Battery);
}

/// CWorldItem keeps a child whose CItem::Spawn found no floor until the engine's FL_KILLME pass, so
/// a later ED_Alloc during map loading cannot reuse that child slot.
#[test]
fn a_world_item_with_no_floor_keeps_its_child_slot_until_the_free_pass() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    let world_item = eng.create_entity().expect("a world_items slot");
    let item = world_item + 1;
    {
        let v = eng.ent_mut(world_item).expect("the world_items edict");
        v.target = "after".to_string();
        v.targetname = "named_item".to_string();
        v.spawnflags = 17;
    }

    assert!(!world_items_spawn(
        &mut game.state,
        &mut eng,
        world_item,
        &[("type".to_string(), "42".to_string())],
    ));

    let v = eng.ent(item).expect("the deferred item");
    assert!(eng.marked_for_removal(item));
    assert_eq!(
        (v.target.as_str(), v.targetname.as_str(), v.spawnflags),
        ("after", "named_item", 17)
    );
    assert_eq!(
        eng.create_entity(),
        Some(item + 1),
        "the marked item still occupies its ED_Alloc slot"
    );
}

/// The physinfo of client edict `ent`, up to its NUL.
fn physinfo(eng: &mut Double, ent: u16) -> String {
    let p = eng.physics_info_string(ent);
    let n = p.0.iter().position(|&b| b == 0).unwrap_or(p.0.len());
    String::from_utf8_lossy(&p.0[..n]).into_owned()
}

/// Pins CItemLongJump::MyTouch, after the spawn's keys: a player with the suit takes the module,
/// "slj" goes to "1" (Info_SetValueForKey moves it to the end) and ItemPickup is sent. A second
/// module is refused.
#[test]
fn the_long_jump_sets_slj_and_is_refused_twice() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    assert_eq!(physinfo(&mut eng, 1), "\\slj\\0\\hl\\1");
    eng.ent_mut(1).expect("player 1").weapons |= WEAPON_SUIT_BIT;
    let lj = item(&mut game, &mut eng, "item_longjump", &[]);
    eng.sent.clear();
    // The dedicated server's suitvolume.
    eng.cvar_register("suitvolume", "0.25", 0);
    eng.files.insert(
        "sound/sentences.txt".to_string(),
        b"HEV_AAx text\nHEV_A1 text\n".to_vec(),
    );
    crate::sentences::init(&mut game.state.sentences, &mut eng);

    game.touch(&mut eng, lj, 1);

    assert!(game.players[&1].long_jump);
    assert_eq!(physinfo(&mut eng, 1), "\\hl\\1\\slj\\1");
    assert_eq!(
        body_of(&game, &eng, Msg::ItemPickup),
        Some(with_name("item_longjump"))
    );
    // EMIT_SOUND_SUIT: suitvolume's 0.25 on CHAN_STATIC, the sentence by number.
    let hev = eng
        .sounds
        .iter()
        .find(|s| s.2 == "!1")
        .expect("the HEV_A1 sentence");
    assert_eq!((hev.0, hev.1, hev.3), (1, CHAN_STATIC, 0.25));

    let second = item(&mut game, &mut eng, "item_longjump", &[]);
    eng.sent.clear();
    game.touch(&mut eng, second, 1);
    assert!(body_of(&game, &eng, Msg::ItemPickup).is_none());
}

/// Pins CDeadHEV's think, SUB_Remove: the corpse spawns with health 4 (BecomeDead halves 8), and
/// half a second later its think sets the health to 0 before REMOVE_ENTITY frees the edict.
#[test]
fn a_dead_hev_suit_drops_its_health_to_zero_as_it_is_removed() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    let ent = eng.create_entity().expect("a free edict");
    eng.ent_mut(ent).expect("the edict").classname = "monster_hevsuit_dead".to_string();
    game.key_value(&mut eng, ent, "classname", "monster_hevsuit_dead");
    assert!(game.spawn(&mut eng, ent));
    assert_eq!(eng.ent(ent).expect("the corpse").health, 4.0);
    assert_eq!(eng.ent(ent).expect("the corpse").nextthink, 0.5);

    eng.set_time(0.5);
    game.think(&mut eng, ent);
    assert_eq!(eng.removed, vec![ent]);
    assert_eq!(eng.removed_health, vec![0.0]);
    assert_eq!(game.state.kind(ent), None);
}

/// A kit of the map comes back after a Counter-Terrorist took it.
#[test]
fn a_defuse_kit_of_the_map_respawns() {
    let mut game = Game::default();
    let mut eng = Double::new(64);
    two_players(&mut game, &mut eng);
    eng.set_time(10.0);
    let kit = item(&mut game, &mut eng, "item_thighpack", &[]);
    let player = game.players.get_mut(&1).expect("player 1");
    player.team = Some(Team::CounterTerrorist);
    game.touch(&mut eng, kit, 1);
    assert!(game.players[&1].has_defuser);
    let v = eng.ent(kit).expect("the kit stays");
    assert_ne!(v.effects & EF_NODRAW, 0);
    assert_eq!(v.nextthink, 40.0);
}
