//! The pistols' damage tables. A CT fires one shot at a T that stands 500 or 100 units away, in
//! each hitgroup, with no armor, with a vest, and with a vest and helmet. Each row is the health
//! lost and the armor left, worked out by hand.
//!
//! The steps, for one row:
//! - FireBullets3 takes the base damage of the weapon and, on the hit at `dist` units,
//!   `iCurrentDamage *= pow(range modifier, dist / 500)`. The int takes the truncation: `D =
//!   (int)(base * pow(mod, dist / 500))`.
//! - TraceAttack multiplies by the hitgroup: head x4, chest x1, stomach x1.25, arms x1, legs
//!   x0.75. The result is a float.
//! - TakeDamage: with armor on the hit group, the ratio is ARMOR_RATIO (0.5) times the weapon's
//!   multiplier from the switch (1.0 when the weapon has none). The armor takes `(D - ratio * D) *
//!   ARMOR_BONUS` (0.5) and the health takes `(int)(ratio * D)`. Without armor on the hit group,
//!   the health takes `(int)D`.
//!
//! The Double's trace returns the hit it is told and no wall between the two, so penetration
//! does not change the numbers; a penetrating weapon's second trace finds nothing (`trace_once`).

use super::trace_attack::{
    HITGROUP_CHEST, HITGROUP_HEAD, HITGROUP_LEFTARM, HITGROUP_LEFTLEG, HITGROUP_STOMACH,
};
use gs_hooks::surface::EngineApi;

use crate::actors::{living, Actors, Tables};
use crate::consts::FL_ONGROUND;
use crate::double::{Double, TraceBlock};
use crate::entity::GameState;
use crate::player::{ArmorType, Team};
use crate::weapons::base::{self, WPNSTATE_ELITE_LEFT, WPNSTATE_USP_SILENCED};
use crate::weapons::{deagle, elite, fiveseven, glock18, p228, usp};

/// The CT who shoots.
const SHOOTER: u16 = 1;
/// The T who is shot.
const VICTIM: u16 = 7;
/// The item entity of the pistol.
const ITEM: u16 = 2;

/// The pistols in the tables. UspSilenced is the USP with its silencer on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pistol {
    Glock18,
    Usp,
    UspSilenced,
    P228,
    Deagle,
    FiveSeven,
    Elite,
}

impl Pistol {
    fn id(self) -> crate::weapons::WeaponId {
        use crate::weapons::WeaponId;
        match self {
            Pistol::Glock18 => WeaponId::Glock18,
            Pistol::Usp | Pistol::UspSilenced => WeaponId::Usp,
            Pistol::P228 => WeaponId::P228,
            Pistol::Deagle => WeaponId::Deagle,
            Pistol::FiveSeven => WeaponId::FiveSeven,
            Pistol::Elite => WeaponId::Elite,
        }
    }

    /// The distance of its FireBullets3 call, the length of the trace: 8192 for the glock18 and the
    /// elite, 4096 for the others. A hit at `dist` units is the trace's fraction `dist / length`
    /// (`flCurrentDistance = fraction * flDistance`).
    fn length(self) -> f32 {
        match self {
            Pistol::Glock18 | Pistol::Elite => 8192.0,
            _ => 4096.0,
        }
    }

    /// The weapon state the pistol holds: the silencer, or the elite's left hand first.
    fn state(self) -> i32 {
        match self {
            Pistol::UspSilenced => WPNSTATE_USP_SILENCED,
            Pistol::Elite => WPNSTATE_ELITE_LEFT,
            _ => 0,
        }
    }

    /// One PrimaryAttack of the pistol by the shooter at ITEM.
    fn fire(self, game: &mut GameState, actors: &mut Actors, eng: &mut Double) {
        match self {
            Pistol::Glock18 => glock18::primary_attack(game, actors, eng, SHOOTER, ITEM),
            Pistol::Usp | Pistol::UspSilenced => {
                usp::primary_attack(game, actors, eng, SHOOTER, ITEM)
            }
            Pistol::P228 => p228::primary_attack(game, actors, eng, SHOOTER, ITEM),
            Pistol::Deagle => deagle::primary_attack(game, actors, eng, SHOOTER, ITEM),
            Pistol::FiveSeven => fiveseven::primary_attack(game, actors, eng, SHOOTER, ITEM),
            Pistol::Elite => elite::primary_attack(game, actors, eng, SHOOTER, ITEM),
        }
    }
}

/// What the victim wears in a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Wear {
    None,
    Vest,
    VestHelm,
}

/// One row of a table: the shot at `dist` units into `group`. `none` is the health lost with
/// no armor; `vest` and `helm` are (health lost, armor left) with a vest and with a vest and
/// helmet. The armor left with no armor is not checked.
struct Row {
    dist: f32,
    group: i32,
    name: &'static str,
    none: f32,
    vest: (f32, f32),
    helm: (f32, f32),
}

/// The world a shot runs in: the CT with `pistol` at ITEM, holding it, and the T at VICTIM
/// wearing `wear`. The tables hold the two players, their teams and the armor.
pub(super) fn stage(pistol: Pistol, wear: Wear) -> (GameState, Double, Tables) {
    let mut game = GameState::default();
    let mut eng = Double::new(16);
    eng.set_time(10.0);
    let shooter = eng.ent_mut(SHOOTER).expect("the shooter");
    shooter.flags = FL_ONGROUND;
    shooter.view_ofs = [0.0, 0.0, 28.0];
    living(&mut eng, VICTIM);
    let armorvalue = if wear == Wear::None { 0.0 } else { 100.0 };
    eng.ent_mut(VICTIM).expect("the victim").armorvalue = armorvalue;

    let mut weapon = base::Weapon::new(pistol.id());
    weapon.clip = 30;
    weapon.accuracy = 0.88;
    weapon.weapon_state = pistol.state();
    game.weapons.set(ITEM, weapon);

    let mut tables = Tables::with_players(&[SHOOTER, VICTIM]);
    let shooter = tables.players.get_mut(&SHOOTER).expect("the shooter");
    shooter.team = Some(Team::CounterTerrorist);
    // The gun the shooter holds sets the armor ratio.
    shooter.active = Some(ITEM);
    let victim = tables.players.get_mut(&VICTIM).expect("the victim");
    victim.team = Some(Team::Terrorist);
    victim.kevlar = match wear {
        Wear::None => ArmorType::None,
        Wear::Vest => ArmorType::Vest,
        Wear::VestHelm => ArmorType::VestHelm,
    };
    (game, eng, tables)
}

/// One shot of `pistol` by the CT at the T, `dist` units away, in `group`. The trace hits the
/// victim once and then finds nothing, so a penetrating gun's second trace does not hit again.
pub(super) fn fire(
    pistol: Pistol,
    dist: f32,
    group: i32,
    game: &mut GameState,
    eng: &mut Double,
    tables: &mut Tables,
) {
    eng.trace_once.push(TraceBlock {
        end: None,
        hit: VICTIM,
        fraction: dist / pistol.length(),
        hitgroup: group,
        normal: [-1.0, 0.0, 0.0],
        texture: None,
    });
    pistol.fire(game, &mut tables.actors(), eng);
}

/// One shot of `pistol` at the victim, `dist` units away, in `group`, with `wear`. Returns the
/// health lost and the armor left.
fn shoot(pistol: Pistol, dist: f32, group: i32, wear: Wear) -> (f32, f32) {
    let (mut game, mut eng, mut tables) = stage(pistol, wear);
    fire(pistol, dist, group, &mut game, &mut eng, &mut tables);
    let v = eng.ent(VICTIM).expect("the victim");
    (100.0 - v.health, v.armorvalue)
}

/// Checks every row of `pistol`'s table: the health lost with no armor, and the health lost and
/// the armor left with a vest and with a vest and helmet.
fn check(pistol: Pistol, rows: &[Row]) {
    for row in rows {
        let at = format!("{pistol:?} {} units {}", row.dist, row.name);
        let (loss, _) = shoot(pistol, row.dist, row.group, Wear::None);
        assert_eq!(loss, row.none, "{at}, no armor");
        for (wear, (want_loss, want_left)) in [(Wear::Vest, row.vest), (Wear::VestHelm, row.helm)] {
            let (loss, left) = shoot(pistol, row.dist, row.group, wear);
            assert_eq!(loss, want_loss, "{at}, {wear:?}: health lost");
            assert!(
                (left - want_left).abs() < 1e-3,
                "{at}, {wear:?}: armor left {left}, want {want_left}"
            );
        }
    }
}

/// Glock18: GLOCK18_DAMAGE 25 (the `#else` side), GLOCK18_RANGE_MODIFER 0.75, sent by the call. The
/// ratio switch multiplies the armor ratio by 1.05.
///
/// At 500 units D = (int)(25 * 0.75) = 18; at 100 units D = (int)(25 * 0.75^0.2) = 23.
/// The hitgroups then give head 72 (x4), chest 18, stomach 22 (18 x 1.25 = 22.5), arm 18,
/// leg 13 (18 x 0.75 = 13.5). Armor: ratio 0.525, so a chest's 18 takes (int)(9.45) = 9 off
/// the health and leaves 100 - (18 - 9.45) * 0.5 = 95.725 on the armor.
#[test]
fn glock18_table() {
    check(
        Pistol::Glock18,
        &[
            Row {
                dist: 500.0,
                group: HITGROUP_HEAD,
                name: "head",
                none: 72.0,
                vest: (72.0, 100.0),
                helm: (37.0, 82.9),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_CHEST,
                name: "chest",
                none: 18.0,
                vest: (9.0, 95.725),
                helm: (9.0, 95.725),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_STOMACH,
                name: "stomach",
                none: 22.0,
                vest: (11.0, 94.65625),
                helm: (11.0, 94.65625),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_LEFTARM,
                name: "arm",
                none: 18.0,
                vest: (9.0, 95.725),
                helm: (9.0, 95.725),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_LEFTLEG,
                name: "leg",
                none: 13.0,
                vest: (13.0, 100.0),
                helm: (13.0, 100.0),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_HEAD,
                name: "head",
                none: 92.0,
                vest: (92.0, 100.0),
                helm: (48.0, 78.15),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_CHEST,
                name: "chest",
                none: 23.0,
                vest: (12.0, 94.5375),
                helm: (12.0, 94.5375),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_STOMACH,
                name: "stomach",
                none: 28.0,
                vest: (15.0, 93.17188),
                helm: (15.0, 93.17188),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_LEFTARM,
                name: "arm",
                none: 23.0,
                vest: (12.0, 94.5375),
                helm: (12.0, 94.5375),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_LEFTLEG,
                name: "leg",
                none: 17.0,
                vest: (17.0, 100.0),
                helm: (17.0, 100.0),
            },
        ],
    );
}

/// USP, the plain one: USP_DAMAGE 34, USP_RANGE_MODIFER 0.79, the `#else` base into the call. The
/// ratio switch has no USP arm, so the armor ratio is 0.5.
///
/// At 500 units D = (int)(34 * 0.79^1) = (int)26.86 = 26; at 100 units D = (int)(34 *
/// 0.79^0.2) = 32. Head 104 (x4) at 500 units, stomach 32 (26 x 1.25 = 32.5), leg 19 (26 x 0.75
/// = 19.5). Armor: a chest's 26 takes 13 off the health and leaves 100 - (26 - 13) * 0.5 = 93.5.
#[test]
fn usp_table() {
    check(
        Pistol::Usp,
        &[
            Row {
                dist: 500.0,
                group: HITGROUP_HEAD,
                name: "head",
                none: 104.0,
                vest: (104.0, 100.0),
                helm: (52.0, 74.0),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_CHEST,
                name: "chest",
                none: 26.0,
                vest: (13.0, 93.5),
                helm: (13.0, 93.5),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_STOMACH,
                name: "stomach",
                none: 32.0,
                vest: (16.0, 91.875),
                helm: (16.0, 91.875),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_LEFTARM,
                name: "arm",
                none: 26.0,
                vest: (13.0, 93.5),
                helm: (13.0, 93.5),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_LEFTLEG,
                name: "leg",
                none: 19.0,
                vest: (19.0, 100.0),
                helm: (19.0, 100.0),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_HEAD,
                name: "head",
                none: 128.0,
                vest: (128.0, 100.0),
                helm: (64.0, 68.0),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_CHEST,
                name: "chest",
                none: 32.0,
                vest: (16.0, 92.0),
                helm: (16.0, 92.0),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_STOMACH,
                name: "stomach",
                none: 40.0,
                vest: (20.0, 90.0),
                helm: (20.0, 90.0),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_LEFTARM,
                name: "arm",
                none: 32.0,
                vest: (16.0, 92.0),
                helm: (16.0, 92.0),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_LEFTLEG,
                name: "leg",
                none: 24.0,
                vest: (24.0, 100.0),
                helm: (24.0, 100.0),
            },
        ],
    );
}

/// USP with the silencer: USP_DAMAGE_SIL 30, the same range modifier and the same call with the
/// silenced base. The armor ratio is 0.5, as the plain USP's.
///
/// At 500 units D = (int)(30 * 0.79) = (int)23.7 = 23; at 100 units D = (int)(30 * 0.79^0.2) =
/// 28. Head 92 (x4) at 500 units, stomach 28 (23 x 1.25 = 28.75), leg 17 (23 x 0.75 = 17.25).
/// A chest's 23 takes 11 off the health and leaves 100 - (23 - 11.5) * 0.5 = 94.25.
#[test]
fn usp_silenced_table() {
    check(
        Pistol::UspSilenced,
        &[
            Row {
                dist: 500.0,
                group: HITGROUP_HEAD,
                name: "head",
                none: 92.0,
                vest: (92.0, 100.0),
                helm: (46.0, 77.0),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_CHEST,
                name: "chest",
                none: 23.0,
                vest: (11.0, 94.25),
                helm: (11.0, 94.25),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_STOMACH,
                name: "stomach",
                none: 28.0,
                vest: (14.0, 92.8125),
                helm: (14.0, 92.8125),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_LEFTARM,
                name: "arm",
                none: 23.0,
                vest: (11.0, 94.25),
                helm: (11.0, 94.25),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_LEFTLEG,
                name: "leg",
                none: 17.0,
                vest: (17.0, 100.0),
                helm: (17.0, 100.0),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_HEAD,
                name: "head",
                none: 112.0,
                vest: (112.0, 100.0),
                helm: (56.0, 72.0),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_CHEST,
                name: "chest",
                none: 28.0,
                vest: (14.0, 93.0),
                helm: (14.0, 93.0),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_STOMACH,
                name: "stomach",
                none: 35.0,
                vest: (17.0, 91.25),
                helm: (17.0, 91.25),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_LEFTARM,
                name: "arm",
                none: 28.0,
                vest: (14.0, 93.0),
                helm: (14.0, 93.0),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_LEFTLEG,
                name: "leg",
                none: 21.0,
                vest: (21.0, 100.0),
                helm: (21.0, 100.0),
            },
        ],
    );
}

/// P228: P228_DAMAGE 32, P228_RANGE_MODIFER 0.8, the `#else` base into the call. The ratio switch
/// multiplies the armor ratio by 1.25, so 0.625.
///
/// At 500 units D = (int)(32 * 0.8) = 25; at 100 units D = (int)(32 * 0.8^0.2) = 30. Head 100
/// (x4) at 500 units, stomach 31 (25 x 1.25 = 31.25), leg 18 (25 x 0.75 = 18.75). Armor: a
/// chest's 25 takes (int)(15.625) = 15 off the health and leaves 100 - (25 - 15.625) * 0.5 =
/// 95.3125.
#[test]
fn p228_table() {
    check(
        Pistol::P228,
        &[
            Row {
                dist: 500.0,
                group: HITGROUP_HEAD,
                name: "head",
                none: 100.0,
                vest: (100.0, 100.0),
                helm: (62.0, 81.25),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_CHEST,
                name: "chest",
                none: 25.0,
                vest: (15.0, 95.3125),
                helm: (15.0, 95.3125),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_STOMACH,
                name: "stomach",
                none: 31.0,
                vest: (19.0, 94.140625),
                helm: (19.0, 94.140625),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_LEFTARM,
                name: "arm",
                none: 25.0,
                vest: (15.0, 95.3125),
                helm: (15.0, 95.3125),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_LEFTLEG,
                name: "leg",
                none: 18.0,
                vest: (18.0, 100.0),
                helm: (18.0, 100.0),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_HEAD,
                name: "head",
                none: 120.0,
                vest: (120.0, 100.0),
                helm: (75.0, 77.5),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_CHEST,
                name: "chest",
                none: 30.0,
                vest: (18.0, 94.375),
                helm: (18.0, 94.375),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_STOMACH,
                name: "stomach",
                none: 37.0,
                vest: (23.0, 92.96875),
                helm: (23.0, 92.96875),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_LEFTARM,
                name: "arm",
                none: 30.0,
                vest: (18.0, 94.375),
                helm: (18.0, 94.375),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_LEFTLEG,
                name: "leg",
                none: 22.0,
                vest: (22.0, 100.0),
                helm: (22.0, 100.0),
            },
        ],
    );
}

/// Desert Eagle: DEAGLE_DAMAGE 54, DEAGLE_RANGE_MODIFER 0.81, the `#else` base into the call, which
/// penetrates twice. The ratio switch multiplies the armor ratio by 1.5, so 0.75.
///
/// At 500 units D = (int)(54 * 0.81) = (int)43.74 = 43; at 100 units D = (int)(54 * 0.81^0.2)
/// = 51. Head 172 (x4) at 500 units, stomach 53 (43 x 1.25 = 53.75), leg 32 (43 x 0.75 =
/// 32.25). Armor: a chest's 43 takes (int)(32.25) = 32 off the health and leaves
/// 100 - (43 - 32.25) * 0.5 = 94.625.
#[test]
fn deagle_table() {
    check(
        Pistol::Deagle,
        &[
            Row {
                dist: 500.0,
                group: HITGROUP_HEAD,
                name: "head",
                none: 172.0,
                vest: (172.0, 100.0),
                helm: (129.0, 78.5),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_CHEST,
                name: "chest",
                none: 43.0,
                vest: (32.0, 94.625),
                helm: (32.0, 94.625),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_STOMACH,
                name: "stomach",
                none: 53.0,
                vest: (40.0, 93.28125),
                helm: (40.0, 93.28125),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_LEFTARM,
                name: "arm",
                none: 43.0,
                vest: (32.0, 94.625),
                helm: (32.0, 94.625),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_LEFTLEG,
                name: "leg",
                none: 32.0,
                vest: (32.0, 100.0),
                helm: (32.0, 100.0),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_HEAD,
                name: "head",
                none: 204.0,
                vest: (204.0, 100.0),
                helm: (153.0, 74.5),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_CHEST,
                name: "chest",
                none: 51.0,
                vest: (38.0, 93.625),
                helm: (38.0, 93.625),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_STOMACH,
                name: "stomach",
                none: 63.0,
                vest: (47.0, 92.03125),
                helm: (47.0, 92.03125),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_LEFTARM,
                name: "arm",
                none: 51.0,
                vest: (38.0, 93.625),
                helm: (38.0, 93.625),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_LEFTLEG,
                name: "leg",
                none: 38.0,
                vest: (38.0, 100.0),
                helm: (38.0, 100.0),
            },
        ],
    );
}

/// Five-seveN: FIVESEVEN_DAMAGE 20, FIVESEVEN_RANGE_MODIFER 0.885, the `#else` base into the call.
/// The ratio switch multiplies the armor ratio by 1.5, so 0.75.
///
/// At 500 units D = (int)(20 * 0.885) = (int)17.7 = 17; at 100 units D = (int)(20 * 0.885^0.2)
/// = 19. Head 68 (x4) at 500 units, stomach 21 (17 x 1.25 = 21.25), leg 12 (17 x 0.75 = 12.75).
/// Armor: a chest's 17 takes (int)(12.75) = 12 off the health and leaves 100 - (17 - 12.75) *
/// 0.5 = 97.875.
#[test]
fn fiveseven_table() {
    check(
        Pistol::FiveSeven,
        &[
            Row {
                dist: 500.0,
                group: HITGROUP_HEAD,
                name: "head",
                none: 68.0,
                vest: (68.0, 100.0),
                helm: (51.0, 91.5),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_CHEST,
                name: "chest",
                none: 17.0,
                vest: (12.0, 97.875),
                helm: (12.0, 97.875),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_STOMACH,
                name: "stomach",
                none: 21.0,
                vest: (15.0, 97.34375),
                helm: (15.0, 97.34375),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_LEFTARM,
                name: "arm",
                none: 17.0,
                vest: (12.0, 97.875),
                helm: (12.0, 97.875),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_LEFTLEG,
                name: "leg",
                none: 12.0,
                vest: (12.0, 100.0),
                helm: (12.0, 100.0),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_HEAD,
                name: "head",
                none: 76.0,
                vest: (76.0, 100.0),
                helm: (57.0, 90.5),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_CHEST,
                name: "chest",
                none: 19.0,
                vest: (14.0, 97.625),
                helm: (14.0, 97.625),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_STOMACH,
                name: "stomach",
                none: 23.0,
                vest: (17.0, 97.03125),
                helm: (17.0, 97.03125),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_LEFTARM,
                name: "arm",
                none: 19.0,
                vest: (14.0, 97.625),
                helm: (14.0, 97.625),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_LEFTLEG,
                name: "leg",
                none: 14.0,
                vest: (14.0, 100.0),
                helm: (14.0, 100.0),
            },
        ],
    );
}

/// Elite: ELITE_DAMAGE 36, ELITE_RANGE_MODIFER 0.75, the `#else` base (one call per hand). The
/// ratio switch multiplies the armor ratio by 1.05.
///
/// At 500 units D = (int)(36 * 0.75) = 27; at 100 units D = (int)(36 * 0.75^0.2) = 33. Head
/// 108 (x4) at 500 units, stomach 33 (27 x 1.25 = 33.75), leg 20 (27 x 0.75 = 20.25). Armor: a
/// chest's 27 takes (int)(14.175) = 14 off the health and leaves 100 - (27 - 14.175) * 0.5 =
/// 93.5875. The 0.75 is exact in binary, so 36 * 0.75 is exactly 27 and the int is 27.
#[test]
fn elite_table() {
    check(
        Pistol::Elite,
        &[
            Row {
                dist: 500.0,
                group: HITGROUP_HEAD,
                name: "head",
                none: 108.0,
                vest: (108.0, 100.0),
                helm: (56.0, 74.35),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_CHEST,
                name: "chest",
                none: 27.0,
                vest: (14.0, 93.5875),
                helm: (14.0, 93.5875),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_STOMACH,
                name: "stomach",
                none: 33.0,
                vest: (17.0, 91.984375),
                helm: (17.0, 91.984375),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_LEFTARM,
                name: "arm",
                none: 27.0,
                vest: (14.0, 93.5875),
                helm: (14.0, 93.5875),
            },
            Row {
                dist: 500.0,
                group: HITGROUP_LEFTLEG,
                name: "leg",
                none: 20.0,
                vest: (20.0, 100.0),
                helm: (20.0, 100.0),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_HEAD,
                name: "head",
                none: 132.0,
                vest: (132.0, 100.0),
                helm: (69.0, 68.65),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_CHEST,
                name: "chest",
                none: 33.0,
                vest: (17.0, 92.1625),
                helm: (17.0, 92.1625),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_STOMACH,
                name: "stomach",
                none: 41.0,
                vest: (21.0, 90.203125),
                helm: (21.0, 90.203125),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_LEFTARM,
                name: "arm",
                none: 33.0,
                vest: (17.0, 92.1625),
                helm: (17.0, 92.1625),
            },
            Row {
                dist: 100.0,
                group: HITGROUP_LEFTLEG,
                name: "leg",
                none: 24.0,
                vest: (24.0, 100.0),
                helm: (24.0, 100.0),
            },
        ],
    );
}
