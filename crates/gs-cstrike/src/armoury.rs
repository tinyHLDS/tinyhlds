//! The armoury_entity, CArmoury: a gun, a grenade, the armor or the shield lying on the floor of a
//! map (fy_ and aim_ maps). A player who touches it takes the item and one of its count; at zero it
//! is hidden, and the round restart draws it again.

use crate::questions;
use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi};

use crate::consts::{EF_NODRAW, MOVETYPE_TOSS, SOLID_NOT, SOLID_TRIGGER};
use crate::entity::GameState;
use crate::entvars::atoi;
use crate::factory::Keys;
use crate::items::drop_to_floor;
use crate::kind::Kind;
use crate::multiplay::Rules;
use crate::player::{ArmorType, Ids, Player};
use crate::restrict;
use crate::weapons::ammo::give_ammo;
use crate::weapons::inventory::{give_named_item, give_named_item_ex, has_player_item};
use crate::weapons::WeaponId;

/// The ArmouryItemPack values the code names.
const ARMOURY_FLASHBANG: i32 = 14;
const ARMOURY_HEGRENADE: i32 = 15;
const ARMOURY_KEVLAR: i32 = 16;
const ARMOURY_ASSAULT: i32 = 17;
const ARMOURY_SMOKEGRENADE: i32 = 18;
pub(crate) const ARMOURY_SHIELD: i32 = 19;
const ARMOURY_GLOCK18: i32 = 24;
const ARMOURY_ELITE: i32 = 26;

/// PISTOL_SLOT.
const PISTOL_SLOT: usize = 2;
/// MAX_NORMAL_BATTERY.
const MAX_NORMAL_BATTERY: f32 = 100.0;

/// CArmoury::m_ItemModels, by ArmouryItemPack.
const ITEM_MODELS: [&str; 30] = [
    "models/w_mp5.mdl",
    "models/w_tmp.mdl",
    "models/w_p90.mdl",
    "models/w_mac10.mdl",
    "models/w_ak47.mdl",
    "models/w_sg552.mdl",
    "models/w_m4a1.mdl",
    "models/w_aug.mdl",
    "models/w_scout.mdl",
    "models/w_g3sg1.mdl",
    "models/w_awp.mdl",
    "models/w_m3.mdl",
    "models/w_xm1014.mdl",
    "models/w_m249.mdl",
    "models/w_flashbang.mdl",
    "models/w_hegrenade.mdl",
    "models/w_kevlar.mdl",
    "models/w_assault.mdl",
    "models/w_smokegrenade.mdl",
    "models/w_shield.mdl",
    "models/w_famas.mdl",
    "models/w_sg550.mdl",
    "models/w_galil.mdl",
    "models/w_ump45.mdl",
    "models/w_glock18.mdl",
    "models/w_usp.mdl",
    "models/w_elite.mdl",
    "models/w_fiveseven.mdl",
    "models/w_p228.mdl",
    "models/w_deagle.mdl",
];

/// One row of armouryItemInfo: the gun, its reserve ammo, the rounds it gives, and the carry limit
/// (MAX_AMMO_*).
#[derive(Clone, Copy)]
struct Gun {
    entity: &'static str,
    ammo: &'static str,
    give: i32,
    max: i32,
}

const fn gun(entity: &'static str, ammo: &'static str, give: i32, max: i32) -> Option<Gun> {
    Some(Gun {
        entity,
        ammo,
        give,
        max,
    })
}

/// armouryItemInfo, by ArmouryItemPack. The items that are not guns have no row.
const GUNS: [Option<Gun>; 30] = [
    gun("weapon_mp5navy", "9mm", 60, 120),
    gun("weapon_tmp", "9mm", 60, 120),
    gun("weapon_p90", "57mm", 50, 100),
    gun("weapon_mac10", "45acp", 60, 100),
    gun("weapon_ak47", "762Nato", 60, 90),
    gun("weapon_sg552", "556Nato", 60, 90),
    gun("weapon_m4a1", "556Nato", 60, 90),
    gun("weapon_aug", "556Nato", 60, 90),
    gun("weapon_scout", "762Nato", 30, 90),
    gun("weapon_g3sg1", "762Nato", 30, 90),
    gun("weapon_awp", "338Magnum", 20, 30),
    gun("weapon_m3", "buckshot", 24, 32),
    gun("weapon_xm1014", "buckshot", 24, 32),
    gun("weapon_m249", "556NatoBox", 60, 200),
    None,
    None,
    None,
    None,
    None,
    None,
    gun("weapon_famas", "556Nato", 90, 90),
    gun("weapon_sg550", "556Nato", 90, 90),
    gun("weapon_galil", "556Nato", 90, 90),
    gun("weapon_ump45", "45acp", 100, 100),
    gun("weapon_glock18", "9mm", 120, 120),
    gun("weapon_usp", "45acp", 100, 100),
    gun("weapon_elite", "9mm", 120, 120),
    gun("weapon_fiveseven", "57mm", 100, 100),
    gun("weapon_p228", "357SIG", 52, 52),
    gun("weapon_deagle", "50AE", 35, 35),
];

/// The three groups the Restart counts an armoury in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Gun,
    Grenade,
    Armour,
}

impl Group {
    /// The group of an armoury item: the grenades, the armor, and every other item as a gun.
    fn of(item: i32) -> Group {
        match item {
            ARMOURY_FLASHBANG | ARMOURY_HEGRENADE => Group::Grenade,
            ARMOURY_KEVLAR | ARMOURY_ASSAULT => Group::Armour,
            _ => Group::Gun,
        }
    }
}

/// The three totals of CHalfLifeMultiplay: the items the map's armouries hold, summed at each
/// armoury's first restart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Totals {
    pub(crate) guns: i32,
    pub(crate) grenades: i32,
    pub(crate) armour: i32,
}

impl Totals {
    fn get_mut(&mut self, group: Group) -> &mut i32 {
        match group {
            Group::Gun => &mut self.guns,
            Group::Grenade => &mut self.grenades,
            Group::Armour => &mut self.armour,
        }
    }
}

/// The fields of one CArmoury.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Armoury {
    /// `m_iItem`, the ArmouryItemPack value.
    pub(crate) item: i32,
    /// `m_iCount`: the items left.
    pub(crate) count: i32,
    /// `m_iInitialCount`: the count the map gave.
    pub(crate) initial_count: i32,
    /// `m_bAlreadyCounted`: the first Restart has added this armoury to the totals.
    pub(crate) already_counted: bool,
}

/// The value of `name` in `keys`. KeyValue runs for each key in map order, so the last one is
/// the value the field has.
fn last_value<'a>(keys: &'a Keys, name: &str) -> Option<&'a str> {
    keys.iter()
        .rev()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// The `item` and `count` keys, read as Q_atoi does. The other keys are the base class's.
fn item_and_count(keys: &Keys) -> (i32, i32) {
    let item = last_value(keys, "item").map_or(0, atoi);
    let count = last_value(keys, "count").map_or(0, atoi);
    (item, count)
}

/// The entry of `item` in a table by ArmouryItemPack. The enum is unsigned, so a negative item is
/// past the end like a large one.
fn row<T: Copy>(table: &[T], item: i32) -> Option<T> {
    usize::try_from(item)
        .ok()
        .and_then(|i| table.get(i).copied())
}

fn precache(eng: &mut dyn EngineApi, item: i32) {
    if let Some(model) = row(&ITEM_MODELS, item) {
        eng.precache_model(model);
    }
}

fn draw(eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.effects &= !EF_NODRAW;
        v.solid = SOLID_TRIGGER;
    }
}

fn hide(eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_NODRAW;
        v.solid = SOLID_NOT;
    }
}

/// SET_MODEL of a studio model empties the size, so without this box a player has to stand on
/// the origin to touch the item.
fn set_object_collision_box(eng: &mut dyn EngineApi, ent: u16) {
    eng.set_object_box(ent, [-16.0, -16.0, 0.0], [16.0, 16.0, 16.0]);
}

/// The count of the armoury `ent`, or 0 for one that is not kept.
fn count_of(game: &GameState, ent: u16) -> i32 {
    game.armouries.get(&ent).map_or(0, |a| a.count)
}

/// `m_iCount--` of the armoury `ent`.
fn take_one(game: &mut GameState, ent: u16) {
    if let Some(a) = game.armouries.get_mut(&ent) {
        a.count -= 1;
    }
}

pub(crate) fn armoury_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    set_object_collision_box(eng, ent);
    let (item, count) = item_and_count(keys);
    precache(eng, item);
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_TOSS;
        v.solid = SOLID_TRIGGER;
    }
    eng.set_size(ent, [-16.0, -16.0, 0.0], [16.0, 16.0, 16.0]);
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    eng.set_origin(ent, origin);
    state.set_kind(ent, Kind::Armoury);
    if let Some(model) = row(&ITEM_MODELS, item) {
        eng.set_model(ent, model);
    }
    let count = if count <= 0 { 1 } else { count };
    if let Some(v) = eng.ent_mut(ent) {
        v.oldorigin = v.origin;
    }
    state.armouries.insert(
        ent,
        Armoury {
            item,
            count,
            initial_count: count,
            already_counted: false,
        },
    );
    true
}

/// Only a map with an escape zone counts the armouries and shares their items by the number of
/// Terrorists, and there the first restart leaves the origin alone.
pub(crate) fn armoury_restart(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &mut Rules,
    ent: u16,
) {
    let allowed = CvarRef::Name("mp_weapons_allow_map_placed");
    if eng.cvar_get_float(allowed) == 0.0 {
        hide(eng, ent);
        return;
    }
    let Some(a) = state.armouries.get_mut(&ent) else {
        return;
    };
    if rules.map_has_escape_zone() {
        let group = Group::of(a.item);
        let total = rules.armoury_totals.get_mut(group);
        if !a.already_counted {
            a.already_counted = true;
            *total = total.wrapping_add(a.initial_count);
            a.count = a.initial_count;
            draw(eng, ent);
            return;
        }
        // An int division, as in C. The product is double until it is stored.
        let share = f64::from(a.initial_count.checked_div(*total).unwrap_or(0));
        let product = share * f64::from(rules.num_t);
        let ratio = match group {
            Group::Grenade => product * 1.75,
            Group::Armour => product,
            Group::Gun => product * 0.85,
        } as f32;
        a.count = ratio as i32;
    } else {
        a.count = a.initial_count;
    }
    if a.count < 1 {
        a.count = 1;
    }
    draw(eng, ent);
    let placed = eng.ent(ent).map_or([0.0; 3], |v| v.oldorigin);
    eng.set_origin(ent, placed);
    drop_to_floor(eng, ent);
}

/// Whether the player's ammo of `name` is at its carry limit (AmmoInventory against MaxAmmoCarry).
fn at_carry_limit(game: &GameState, player: &Player, name: &str) -> bool {
    let index = game.registry.ammo_index(Some(name));
    let have = usize::try_from(index)
        .ok()
        .and_then(|i| player.ammo.get(i).copied())
        .unwrap_or(-1);
    have >= game.registry.max_ammo_carry(name)
}

/// The ItemID of the armoury item, -1 (ITEM_NONE) for one the game does not have.
fn item_id(item: i32) -> i32 {
    match item {
        ARMOURY_FLASHBANG => WeaponId::Flashbang as i32,
        ARMOURY_HEGRENADE => WeaponId::HeGrenade as i32,
        ARMOURY_SMOKEGRENADE => WeaponId::SmokeGrenade as i32,
        ARMOURY_KEVLAR => restrict::ITEM_KEVLAR,
        ARMOURY_ASSAULT => restrict::ITEM_ASSAULT,
        ARMOURY_SHIELD => restrict::ITEM_SHIELDGUN,
        _ => row(&GUNS, item)
            .flatten()
            .and_then(|gun| restrict::item_id_by_name(gun.entity))
            .unwrap_or(-1),
    }
}

/// Each refusal returns before the count test that hides the armoury. An item past the table reads
/// past armouryItemInfo in the original; here it gives nothing.
#[allow(clippy::too_many_arguments)]
pub(crate) fn armoury_touch(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    other: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    if !crate::questions::asked_player(hooks, eng, other) {
        return;
    }
    let Some(player) = players.get(&other) else {
        return;
    };
    if player.is_vip {
        return;
    }
    let Some(item) = game.armouries.get(&ent).map(|a| a.item) else {
        return;
    };
    let kind = restrict::ITEM_TYPE_TOUCHED;
    if restrict::has_restrict_item(eng, other, item_id(item), kind, hooks) {
        return;
    }
    if questions::asked_bot(hooks, eng, other, player) && !game.bots.is_armoury_useable(eng, item) {
        return;
    }
    if count_of(game, ent) > 0 {
        if let Some(gun) = row(&GUNS, item).flatten() {
            if item >= ARMOURY_GLOCK18 {
                if player.items[PISTOL_SLOT].is_some()
                    || (player.has_shield() && item == ARMOURY_ELITE)
                {
                    return;
                }
            } else if player.has_primary {
                return;
            }
            take_one(game, ent);
            give_named_item_ex(game, eng, ids, rules, players, other, gun.entity, hooks);
            if let Some(player) = players.get_mut(&other) {
                give_ammo(
                    &game.registry,
                    eng,
                    ids,
                    other,
                    player,
                    gun.give,
                    Some(gun.ammo),
                    gun.max,
                    hooks,
                );
            }
        } else {
            let full_armor = eng
                .ent(other)
                .is_some_and(|v| v.armorvalue >= MAX_NORMAL_BATTERY);
            let (refused, name) = match item {
                ARMOURY_FLASHBANG => (
                    at_carry_limit(game, player, "Flashbang"),
                    "weapon_flashbang",
                ),
                ARMOURY_HEGRENADE => (
                    at_carry_limit(game, player, "HEGrenade"),
                    "weapon_hegrenade",
                ),
                ARMOURY_SMOKEGRENADE => (
                    at_carry_limit(game, player, "SmokeGrenade"),
                    "weapon_smokegrenade",
                ),
                ARMOURY_KEVLAR => (
                    player.kevlar != ArmorType::None && full_armor,
                    "item_kevlar",
                ),
                ARMOURY_ASSAULT => (
                    player.kevlar == ArmorType::VestHelm && full_armor,
                    "item_assaultsuit",
                ),
                ARMOURY_SHIELD => (
                    player.has_primary || has_player_item(game, player, WeaponId::Elite),
                    "weapon_shield",
                ),
                _ => return,
            };
            if refused {
                return;
            }
            if item == ARMOURY_SHIELD {
                give_named_item_ex(game, eng, ids, rules, players, other, name, hooks);
            } else {
                give_named_item(game, eng, ids, rules, players, other, name, hooks);
            }
            take_one(game, ent);
        }
    }
    if count_of(game, ent) == 0 {
        hide(eng, ent);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use gs_hooks::surface::GameDll;

    use super::*;
    use crate::double::Double;
    use crate::player::usermsg::Msg;
    use crate::Game;

    /// Sets an entity up from its keys, as the map loader does.
    pub(crate) fn entity(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) {
        for (k, v) in keys {
            game.key_value(eng, ent, k, v);
        }
        game.spawn(eng, ent);
    }

    /// The map of the armoury tests: the server is up, the worldspawn and one spawn point are in,
    /// and clients 1 and 2 have joined a team and a class, so both are alive on the spawn point.
    pub(crate) fn two_players(game: &mut Game, eng: &mut Double) {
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
        // A second spawn point, so the second client does not spawn on the first one's place.
        entity(
            game,
            eng,
            5,
            &[
                ("classname", "info_player_deathmatch"),
                ("origin", "1300 -1000 224"),
                ("angles", "0 90 0"),
            ],
        );
        for client in [1, 2] {
            game.client_put_in_server(eng, client);
            game.player_pre_think(eng, client);
            game.player_pre_think(eng, client);
            assert!(game.client_command(eng, client, "jointeam 5"));
            assert!(game.client_command(eng, client, "joinclass 1"));
            game.player_pre_think(eng, client);
        }
        eng.sent.clear();
        eng.removed.clear();
    }

    /// An armoury_entity of item `item` with `count` items, in a fresh edict. A reused edict can
    /// still carry the EF_NODRAW of an entity it held before, so the test takes a new one.
    pub(crate) fn armoury(game: &mut Game, eng: &mut Double, item: &str, count: &str) -> u16 {
        let ent = eng.create_entity().expect("a free edict");
        entity(
            game,
            eng,
            ent,
            &[
                ("classname", "armoury_entity"),
                ("item", item),
                ("count", count),
                ("origin", "1088 -1000 224"),
            ],
        );
        ent
    }

    /// The body of the first message of `msg` sent to anyone.
    pub(crate) fn body_of(game: &Game, eng: &Double, msg: Msg) -> Option<Vec<u8>> {
        let kind = game.ids.get(msg);
        eng.sent
            .iter()
            .find(|(_, k, _)| *k == kind)
            .map(|(_, _, body)| body.clone())
    }

    /// Pins the ArmouryTouch primary branch: an armoury of MP5s with two in it. A player with no
    /// primary takes the gun: one comes off the count, GiveNamedItem gives the weapon
    /// and GiveAmmo gives the 60 reserve rounds, with WeapPickup and AmmoPickup
    /// sent. The count is 1 and the armoury is still drawn. The second player takes the last one,
    /// the count is 0, and Hide sets EF_NODRAW.
    #[test]
    fn an_armoury_gives_its_gun_and_hides_when_the_count_runs_out() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        two_players(&mut game, &mut eng);
        let arm = armoury(&mut game, &mut eng, "0", "2");
        assert_eq!(game.state.kind(arm), Some(Kind::Armoury));
        eng.sent.clear();

        let ammo = game.state.registry.ammo_index(Some("9mm")) as usize;
        let before = game.players[&1].ammo[ammo];

        game.touch(&mut eng, arm, 1);

        assert_eq!(game.state.armouries[&arm].count, 1);
        assert!(game.players[&1].items[1].is_some(), "the MP5 is given");
        assert_eq!(game.players[&1].ammo[ammo], before + 60);
        assert!(body_of(&game, &eng, Msg::WeapPickup).is_some());
        assert_eq!(
            body_of(&game, &eng, Msg::AmmoPickup),
            Some(vec![ammo as u8, 60])
        );
        assert_eq!(eng.ent(arm).expect("the armoury").effects & EF_NODRAW, 0);

        eng.sent.clear();
        game.touch(&mut eng, arm, 2);

        assert_eq!(game.state.armouries[&arm].count, 0);
        assert!(game.players[&2].items[1].is_some(), "the last MP5 is given");
        assert_ne!(eng.ent(arm).expect("the armoury").effects & EF_NODRAW, 0);
        assert_eq!(eng.ent(arm).expect("the armoury").solid, SOLID_NOT);
    }

    /// Pins the ArmouryTouch primary check: a player who holds a primary returns before anything is
    /// taken. The count stays 2, no gun or ammo is given, and no pickup message goes out.
    #[test]
    fn a_player_who_has_a_primary_takes_nothing() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        two_players(&mut game, &mut eng);
        let arm = armoury(&mut game, &mut eng, "0", "2");
        let m3 = crate::weapons::inventory::give_named_item(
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
        eng.sent.clear();

        game.touch(&mut eng, arm, 1);

        assert_eq!(game.state.armouries[&arm].count, 2);
        assert_eq!(game.players[&1].items[1], Some(m3));
        assert!(body_of(&game, &eng, Msg::WeapPickup).is_none());
        assert!(body_of(&game, &eng, Msg::AmmoPickup).is_none());
    }

    /// The armoury's edict, which every test has made.
    fn edict(eng: &Double, arm: u16) -> &gs_hooks::surface::EntVars {
        eng.ent(arm).expect("the armoury")
    }

    /// Takes every item off client `client`, the spawn pistol too.
    fn strip(game: &mut Game, eng: &mut Double, client: u16) {
        let (state, mut actors) = game.split();
        crate::weapons::inventory::remove_all_items(state, &mut actors, eng, client, false);
        eng.sent.clear();
    }

    /// The weapon id in slot `slot` of client `client`.
    fn held(game: &Game, client: u16, slot: usize) -> Option<WeaponId> {
        let item = game.players[&client].items[slot]?;
        game.state.weapons.get(item).map(|w| w.id)
    }

    /// Pins Restart without an escape zone. Every restart, not only the first, gives back the map's
    /// full count, draws the armoury, and puts it back on the floor under its placed origin. No
    /// armoury is counted.
    #[test]
    fn each_restart_gives_back_the_full_count_and_the_origin() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        two_players(&mut game, &mut eng);
        let arm = armoury(&mut game, &mut eng, "0", "2");
        eng.walls
            .push(([1000.0, -1100.0, 100.0], [1200.0, -900.0, 200.0]));

        for _ in 0..2 {
            for client in [1, 2] {
                strip(&mut game, &mut eng, client);
                game.touch(&mut eng, arm, client);
            }
            assert_eq!(game.state.armouries[&arm].count, 0);
            eng.ent_mut(arm).expect("the armoury").origin = [0.0; 3];

            armoury_restart(&mut game.state, &mut eng, &mut game.rules, arm);

            assert_eq!(game.state.armouries[&arm].count, 2);
            assert_eq!(game.rules.armoury_totals, Totals::default());
            let v = edict(&eng, arm);
            assert_eq!(v.effects & EF_NODRAW, 0);
            assert_eq!(v.solid, SOLID_TRIGGER);
            assert_eq!((v.origin[0], v.origin[1]), (1088.0, -1000.0));
            assert!((v.origin[2] - 200.0).abs() < 0.1, "{:?}", v.origin);
        }
    }

    /// Pins Restart with an escape zone. The first restart counts each armoury into its group and
    /// leaves the origin. A later one gives the group's share of the Terrorists: 4 * 0.85 is 3
    /// guns, 4 * 1.75 is 7 grenades and 4 * 1 is 4 vests. Two gun armouries have an int share of 0,
    /// so each falls to the least count, 1.
    #[test]
    fn an_escape_map_shares_the_items_by_the_terrorists() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        two_players(&mut game, &mut eng);
        let zone = eng.create_entity().expect("a free edict");
        eng.ent_mut(zone).expect("the zone").classname = "func_escapezone".to_string();
        game.rules.activate(&mut eng, &Default::default());
        assert!(game.rules.map_has_escape_zone());
        game.rules.num_t = 4;
        let arms = ["0", "15", "16"].map(|item| armoury(&mut game, &mut eng, item, "2"));
        let restart = |game: &mut Game, eng: &mut Double, arm| {
            armoury_restart(&mut game.state, eng, &mut game.rules, arm);
            game.state.armouries[&arm].count
        };

        eng.ent_mut(arms[0]).expect("the armoury").origin = [0.0; 3];
        assert_eq!(arms.map(|arm| restart(&mut game, &mut eng, arm)), [2; 3]);
        assert_eq!(edict(&eng, arms[0]).origin, [0.0; 3]);
        assert_eq!(arms.map(|arm| restart(&mut game, &mut eng, arm)), [3, 7, 4]);
        assert_eq!(edict(&eng, arms[0]).origin, [1088.0, -1000.0, 224.0]);

        let second = armoury(&mut game, &mut eng, "19", "2");
        assert_eq!(restart(&mut game, &mut eng, second), 2);
        assert_eq!(restart(&mut game, &mut eng, second), 1);
        assert_eq!(restart(&mut game, &mut eng, arms[0]), 1);
    }

    /// Pins the mp_weapons_allow_map_placed test of Restart: at 0 the armoury hides, and the next
    /// restart with the cvar on shows it.
    #[test]
    fn a_restart_hides_the_armoury_when_map_weapons_are_off() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        two_players(&mut game, &mut eng);
        let arm = armoury(&mut game, &mut eng, "0", "2");
        let cvar = CvarRef::Name("mp_weapons_allow_map_placed");

        eng.cvar_set_string(cvar, "0");
        armoury_restart(&mut game.state, &mut eng, &mut game.rules, arm);
        assert_ne!(edict(&eng, arm).effects & EF_NODRAW, 0);
        assert_eq!(edict(&eng, arm).solid, SOLID_NOT);

        eng.cvar_set_string(cvar, "1");
        armoury_restart(&mut game.state, &mut eng, &mut game.rules, arm);
        assert_eq!(edict(&eng, arm).effects & EF_NODRAW, 0);
        assert_eq!(edict(&eng, arm).solid, SOLID_TRIGGER);
    }

    /// Pins the pistol branch of ArmouryTouch: a player with a pistol takes nothing, and one
    /// without gets the Deagle and 35 rounds, his primary or not.
    #[test]
    fn a_pistol_armoury_gives_only_to_a_player_without_a_pistol() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        two_players(&mut game, &mut eng);
        let arm = armoury(&mut game, &mut eng, "29", "2");
        let gun = armoury(&mut game, &mut eng, "20", "1");
        let ammo = game.state.registry.ammo_index(Some("50AE")) as usize;
        let spawn_pistol = held(&game, 1, 2);
        assert!(spawn_pistol.is_some());

        game.touch(&mut eng, arm, 1);
        assert_eq!(game.state.armouries[&arm].count, 2);
        assert_eq!(held(&game, 1, 2), spawn_pistol);

        strip(&mut game, &mut eng, 1);
        game.touch(&mut eng, gun, 1);
        assert_eq!(held(&game, 1, 1), Some(WeaponId::Famas));
        game.touch(&mut eng, arm, 1);
        assert_eq!(game.state.armouries[&arm].count, 1);
        assert_eq!(held(&game, 1, 2), Some(WeaponId::Deagle));
        assert_eq!(game.players[&1].ammo[ammo], 35);
    }

    /// Pins the shield rules of ArmouryTouch: a shield owner gets no Elites, an Elite owner gets no
    /// shield, and a primary refuses the shield too.
    #[test]
    fn the_shield_and_the_elites_refuse_each_other() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        two_players(&mut game, &mut eng);
        strip(&mut game, &mut eng, 1);
        strip(&mut game, &mut eng, 2);
        let shield = armoury(&mut game, &mut eng, "19", "3");
        let elite = armoury(&mut game, &mut eng, "26", "3");

        game.touch(&mut eng, shield, 1);
        assert!(game.players[&1].has_shield());
        assert_eq!(game.state.armouries[&shield].count, 2);
        game.touch(&mut eng, elite, 1);
        assert_eq!(held(&game, 1, 2), None);
        assert_eq!(game.state.armouries[&elite].count, 3);

        game.touch(&mut eng, elite, 2);
        assert_eq!(held(&game, 2, 2), Some(WeaponId::Elite));
        game.touch(&mut eng, shield, 2);
        assert!(!game.players[&2].has_shield());

        strip(&mut game, &mut eng, 2);
        let gun = armoury(&mut game, &mut eng, "4", "1");
        game.touch(&mut eng, gun, 2);
        game.touch(&mut eng, shield, 2);
        assert!(!game.players[&2].has_shield());
        assert_eq!(game.state.armouries[&shield].count, 2);
    }

    /// Pins the armor refusals of ArmouryTouch: only full armor refuses, so a worn vest is
    /// repaired. A full vest still takes the helmet.
    #[test]
    fn an_armor_armoury_refuses_only_full_armor() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        two_players(&mut game, &mut eng);
        // The given item has to find a floor, or CItem::Spawn removes it.
        eng.walls
            .push(([1000.0, -1100.0, 100.0], [1400.0, -900.0, 150.0]));
        let vest = armoury(&mut game, &mut eng, "16", "4");
        let suit = armoury(&mut game, &mut eng, "17", "4");
        let armor = |eng: &Double| eng.ent(1).expect("the player").armorvalue;

        game.touch(&mut eng, vest, 1);
        game.touch(&mut eng, vest, 1);
        assert_eq!(game.players[&1].kevlar, ArmorType::Vest);
        assert_eq!(game.state.armouries[&vest].count, 3);

        eng.ent_mut(1).expect("the player").armorvalue = 40.0;
        game.touch(&mut eng, vest, 1);
        assert_eq!(armor(&eng), 100.0);
        assert_eq!(game.state.armouries[&vest].count, 2);

        game.touch(&mut eng, suit, 1);
        game.touch(&mut eng, suit, 1);
        assert_eq!(game.players[&1].kevlar, ArmorType::VestHelm);
        assert_eq!(game.state.armouries[&suit].count, 3);
    }

    /// Pins SetObjectCollisionBox: the engine links the armoury with a box 16 units a side and 16
    /// up.
    #[test]
    fn the_armoury_gives_the_engine_its_box() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        two_players(&mut game, &mut eng);
        let arm = armoury(&mut game, &mut eng, "29", "1");
        assert_eq!(
            eng.object_boxes[&arm],
            ([-16.0, -16.0, 0.0], [16.0, 16.0, 16.0])
        );
    }

    /// Pins the ArmouryTouch HE case: an armoury of HE grenades with two in it. The first touch
    /// gives one grenade and the count goes to 1. The carry limit of HE grenades is 1
    /// (MaxAmmoCarry), so the second touch returns and gives nothing: the count stays 1 and the
    /// player holds one.
    #[test]
    fn an_he_armoury_stops_at_the_carry_limit() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        two_players(&mut game, &mut eng);
        let arm = armoury(&mut game, &mut eng, "15", "2");
        let he = game.state.registry.ammo_index(Some("HEGrenade")) as usize;

        game.touch(&mut eng, arm, 1);
        assert_eq!(game.players[&1].ammo[he], 1);
        assert_eq!(game.state.armouries[&arm].count, 1);

        game.touch(&mut eng, arm, 1);
        assert_eq!(
            game.players[&1].ammo[he], 1,
            "the second grenade is refused"
        );
        assert_eq!(game.state.armouries[&arm].count, 1);
    }
}
