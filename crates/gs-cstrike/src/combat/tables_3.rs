//! The rifles' damage table: one shot of each of ak47, m4a1 (unsilenced and silenced), famas
//! (single and burst round one), galil and m249 at a T that stands 500 units away, with no armor,
//! in the head, the chest and the stomach. The pipeline is the one tables_smg.rs uses: FireBullets3
//! truncates `base * range_modifier^(dist/500)` to an int, then TraceAttack multiplies by the
//! hitgroup, and with no armor the health takes the float as an int.

use super::trace_attack::{HITGROUP_CHEST, HITGROUP_HEAD, HITGROUP_STOMACH};

use crate::actors::{living, Actors, Tables};
use crate::consts::FL_ONGROUND;
use crate::double::{Double, TraceBlock};
use crate::entity::GameState;
use crate::player::Team;
use crate::weapons::base;
use crate::weapons::{ak47, famas, galil, m249, m4a1, WeaponId};
use gs_hooks::surface::EngineApi;

/// The CT who shoots.
const SHOOTER: u16 = 1;
/// The T who is shot.
const VICTIM: u16 = 7;
/// The item entity of the rifle.
const ITEM: u16 = 2;
/// WPNSTATE_M4A1_SILENCED (bit 2) and WPNSTATE_FAMAS_BURST_MODE (bit 4).
const WPNSTATE_M4A1_SILENCED: i32 = 1 << 2;
const WPNSTATE_FAMAS_BURST_MODE: i32 = 1 << 4;

/// The rows of the table: each rifle, and the two states that change its damage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rifle {
    Ak47,
    M4a1,
    M4a1Silenced,
    Famas,
    FamasBurst,
    Galil,
    M249,
}

impl Rifle {
    fn id(self) -> WeaponId {
        match self {
            Rifle::Ak47 => WeaponId::Ak47,
            Rifle::M4a1 | Rifle::M4a1Silenced => WeaponId::M4a1,
            Rifle::Famas | Rifle::FamasBurst => WeaponId::Famas,
            Rifle::Galil => WeaponId::Galil,
            Rifle::M249 => WeaponId::M249,
        }
    }

    /// The weapon_state bits the row starts with.
    fn state(self) -> i32 {
        match self {
            Rifle::M4a1Silenced => WPNSTATE_M4A1_SILENCED,
            Rifle::FamasBurst => WPNSTATE_FAMAS_BURST_MODE,
            _ => 0,
        }
    }

    /// The FireBullets3 distance of every rifle is 8192 (for example). A hit at `dist` units is the
    /// trace's fraction `dist / 8192`.
    fn length(self) -> f32 {
        8192.0
    }

    /// One PrimaryAttack of the rifle by the shooter at ITEM.
    fn fire(self, game: &mut GameState, actors: &mut Actors, eng: &mut Double) {
        match self {
            Rifle::Ak47 => ak47::primary_attack(game, actors, eng, SHOOTER, ITEM),
            Rifle::M4a1 | Rifle::M4a1Silenced => {
                m4a1::primary_attack(game, actors, eng, SHOOTER, ITEM)
            }
            Rifle::Famas | Rifle::FamasBurst => {
                famas::primary_attack(game, actors, eng, SHOOTER, ITEM)
            }
            Rifle::Galil => galil::primary_attack(game, actors, eng, SHOOTER, ITEM),
            Rifle::M249 => m249::primary_attack(game, actors, eng, SHOOTER, ITEM),
        }
    }
}

/// The world a shot runs in: the CT with `rifle` at ITEM, holding it, and an unarmored T at VICTIM.
fn stage(rifle: Rifle) -> (GameState, Double, Tables) {
    let mut game = GameState::default();
    let mut eng = Double::new(16);
    eng.set_time(10.0);
    let shooter = eng.ent_mut(SHOOTER).expect("the shooter");
    shooter.flags = FL_ONGROUND;
    shooter.view_ofs = [0.0, 0.0, 28.0];
    living(&mut eng, VICTIM);

    let mut weapon = base::Weapon::new(rifle.id());
    weapon.clip = 30;
    weapon.accuracy = 0.5;
    weapon.weapon_state = rifle.state();
    game.weapons.set(ITEM, weapon);

    let mut tables = Tables::with_players(&[SHOOTER, VICTIM]);
    let shooter = tables.players.get_mut(&SHOOTER).expect("the shooter");
    shooter.team = Some(Team::CounterTerrorist);
    shooter.active = Some(ITEM);
    let victim = tables.players.get_mut(&VICTIM).expect("the victim");
    victim.team = Some(Team::Terrorist);
    (game, eng, tables)
}

/// The health the T loses to one shot of `rifle` at `dist` units into `group`, with no armor.
fn health_lost(rifle: Rifle, dist: f32, group: i32) -> f32 {
    let (mut game, mut eng, mut tables) = stage(rifle);
    eng.trace_once.push(TraceBlock {
        end: None,
        hit: VICTIM,
        fraction: dist / rifle.length(),
        hitgroup: group,
        normal: [-1.0, 0.0, 0.0],
        texture: None,
    });
    rifle.fire(&mut game, &mut tables.actors(), &mut eng);
    100.0 - eng.ent(VICTIM).expect("the victim").health
}

/// The health lost at 500 units with no armor, per hitgroup. The int of `base * mod` at 500
/// units is ak47 36 x 0.98 = 35, m4a1 32 x 0.97 = 31, silenced m4a1 33 x 0.95 = 31, famas 30 x
/// 0.96 = 28, the burst's first round 34 x 0.96 = 32, galil 30 x 0.98 = 29 and m249 32 x 0.97 =
/// 31. The head is x4, the chest x1, and the stomach x1.25 (of the int).
#[test]
fn rifle_head_chest_and_stomach_at_500_units_with_no_armor() {
    let rows: [(Rifle, f32, f32, f32); 7] = [
        (Rifle::Ak47, 140.0, 35.0, 43.0),
        (Rifle::M4a1, 124.0, 31.0, 38.0),
        (Rifle::M4a1Silenced, 124.0, 31.0, 38.0),
        (Rifle::Famas, 112.0, 28.0, 35.0),
        (Rifle::FamasBurst, 128.0, 32.0, 40.0),
        (Rifle::Galil, 116.0, 29.0, 36.0),
        (Rifle::M249, 124.0, 31.0, 38.0),
    ];
    for (rifle, head, chest, stomach) in rows {
        assert_eq!(
            health_lost(rifle, 500.0, HITGROUP_HEAD),
            head,
            "{rifle:?} head"
        );
        assert_eq!(
            health_lost(rifle, 500.0, HITGROUP_CHEST),
            chest,
            "{rifle:?} chest"
        );
        assert_eq!(
            health_lost(rifle, 500.0, HITGROUP_STOMACH),
            stomach,
            "{rifle:?} stomach"
        );
    }
}
