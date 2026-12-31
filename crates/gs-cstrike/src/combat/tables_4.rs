//! The scoped rifles' damage table: one shot of each of aug, sg552, scout, awp, g3sg1 and sg550 at
//! a T that stands 500 units away, with no armor, in the head, the chest and the stomach. The
//! pipeline is the one tables_smg.rs and tables.rs describe: FireBullets3 truncates `base *
//! range_modifier^(dist/500)` to an int, then TraceAttack multiplies by the hitgroup, and with no
//! armor the health takes the float as an int.

use super::trace_attack::{HITGROUP_CHEST, HITGROUP_HEAD, HITGROUP_STOMACH};

use crate::actors::{living, Actors, Tables};
use crate::consts::FL_ONGROUND;
use crate::double::{Double, TraceBlock};
use crate::entity::GameState;
use crate::player::Team;
use crate::weapons::base;
use crate::weapons::{aug, awp, g3sg1, scout, sg550, sg552, WeaponId};
use gs_hooks::surface::EngineApi;

/// The CT who shoots.
const SHOOTER: u16 = 1;
/// The T who is shot.
const VICTIM: u16 = 7;
/// The item entity of the rifle.
const ITEM: u16 = 2;

/// The scoped rifles in the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rifle {
    Aug,
    Sg552,
    Scout,
    Awp,
    G3sg1,
    Sg550,
}

impl Rifle {
    fn id(self) -> WeaponId {
        match self {
            Rifle::Aug => WeaponId::Aug,
            Rifle::Sg552 => WeaponId::Sg552,
            Rifle::Scout => WeaponId::Scout,
            Rifle::Awp => WeaponId::Awp,
            Rifle::G3sg1 => WeaponId::G3sg1,
            Rifle::Sg550 => WeaponId::Sg550,
        }
    }

    /// The FireBullets3 distance of every rifle is 8192 (the `distance` of each weapon's Fire). A hit at `dist` units is the trace's fraction `dist / 8192`.
    fn length(self) -> f32 {
        8192.0
    }

    /// One PrimaryAttack of the rifle by the shooter at ITEM.
    fn fire(self, game: &mut GameState, actors: &mut Actors, eng: &mut Double) {
        match self {
            Rifle::Aug => aug::primary_attack(game, actors, eng, SHOOTER, ITEM),
            Rifle::Sg552 => sg552::primary_attack(game, actors, eng, SHOOTER, ITEM),
            Rifle::Scout => scout::primary_attack(game, actors, eng, SHOOTER, ITEM),
            Rifle::Awp => awp::primary_attack(game, actors, eng, SHOOTER, ITEM),
            Rifle::G3sg1 => g3sg1::primary_attack(game, actors, eng, SHOOTER, ITEM),
            Rifle::Sg550 => sg550::primary_attack(game, actors, eng, SHOOTER, ITEM),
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
/// units is aug 32 x 0.96 = 30, sg552 33 x 0.955 = 31, scout 75 x 0.98 = 73, awp 115 x 0.99 = 113,
/// g3sg1 80 x 0.98 = 78 and sg550 70 x 0.98 = 68. The head is x4, the chest x1, and the stomach
/// x1.25 (of the int, truncated).
#[test]
fn rifle_head_chest_and_stomach_at_500_units_with_no_armor() {
    let rows: [(Rifle, f32, f32, f32); 6] = [
        (Rifle::Aug, 120.0, 30.0, 37.0),
        (Rifle::Sg552, 124.0, 31.0, 38.0),
        (Rifle::Scout, 292.0, 73.0, 91.0),
        (Rifle::Awp, 452.0, 113.0, 141.0),
        (Rifle::G3sg1, 312.0, 78.0, 97.0),
        (Rifle::Sg550, 272.0, 68.0, 85.0),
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
