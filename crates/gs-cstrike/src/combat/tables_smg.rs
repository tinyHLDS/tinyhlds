//! The SMGs' damage table: one shot of each of mp5navy, tmp, p90, mac10 and ump45 at a T that
//! stands 500 units away, with no armor, in the head, the chest and the stomach. The pipeline is
//! the one tables.rs describes: FireBullets3 truncates `base * range_modifier^(dist/500)` to an
//! int, then TraceAttack multiplies by the hitgroup, and with no armor the health takes the float
//! as an int.

use super::trace_attack::{HITGROUP_CHEST, HITGROUP_HEAD, HITGROUP_STOMACH};

use crate::actors::{living, Actors, Tables};
use crate::consts::FL_ONGROUND;
use crate::double::{Double, TraceBlock};
use crate::entity::GameState;
use crate::player::Team;
use crate::weapons::base;
use crate::weapons::{mac10, mp5navy, p90, tmp, ump45, WeaponId};
use gs_hooks::surface::EngineApi;

/// The CT who shoots.
const SHOOTER: u16 = 1;
/// The T who is shot.
const VICTIM: u16 = 7;
/// The item entity of the SMG.
const ITEM: u16 = 2;

/// The SMGs in the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Smg {
    Mp5n,
    Tmp,
    P90,
    Mac10,
    Ump45,
}

impl Smg {
    fn id(self) -> WeaponId {
        match self {
            Smg::Mp5n => WeaponId::Mp5n,
            Smg::Tmp => WeaponId::Tmp,
            Smg::P90 => WeaponId::P90,
            Smg::Mac10 => WeaponId::Mac10,
            Smg::Ump45 => WeaponId::Ump45,
        }
    }

    /// The FireBullets3 distance of every SMG is 8192 (for example). A hit at `dist` units is the
    /// trace's fraction `dist / 8192`.
    fn length(self) -> f32 {
        8192.0
    }

    /// One PrimaryAttack of the SMG by the shooter at ITEM.
    fn fire(self, game: &mut GameState, actors: &mut Actors, eng: &mut Double) {
        match self {
            Smg::Mp5n => mp5navy::primary_attack(game, actors, eng, SHOOTER, ITEM),
            Smg::Tmp => tmp::primary_attack(game, actors, eng, SHOOTER, ITEM),
            Smg::P90 => p90::primary_attack(game, actors, eng, SHOOTER, ITEM),
            Smg::Mac10 => mac10::primary_attack(game, actors, eng, SHOOTER, ITEM),
            Smg::Ump45 => ump45::primary_attack(game, actors, eng, SHOOTER, ITEM),
        }
    }
}

/// The world a shot runs in: the CT with `smg` at ITEM, holding it, and an unarmored T at VICTIM.
fn stage(smg: Smg) -> (GameState, Double, Tables) {
    let mut game = GameState::default();
    let mut eng = Double::new(16);
    eng.set_time(10.0);
    let shooter = eng.ent_mut(SHOOTER).expect("the shooter");
    shooter.flags = FL_ONGROUND;
    shooter.view_ofs = [0.0, 0.0, 28.0];
    living(&mut eng, VICTIM);

    let mut weapon = base::Weapon::new(smg.id());
    weapon.clip = 30;
    weapon.accuracy = 0.5;
    game.weapons.set(ITEM, weapon);

    let mut tables = Tables::with_players(&[SHOOTER, VICTIM]);
    let shooter = tables.players.get_mut(&SHOOTER).expect("the shooter");
    shooter.team = Some(Team::CounterTerrorist);
    shooter.active = Some(ITEM);
    let victim = tables.players.get_mut(&VICTIM).expect("the victim");
    victim.team = Some(Team::Terrorist);
    (game, eng, tables)
}

/// The health the T loses to one shot of `smg` at `dist` units into `group`, with no armor.
fn health_lost(smg: Smg, dist: f32, group: i32) -> f32 {
    let (mut game, mut eng, mut tables) = stage(smg);
    eng.trace_once.push(TraceBlock {
        end: None,
        hit: VICTIM,
        fraction: dist / smg.length(),
        hitgroup: group,
        normal: [-1.0, 0.0, 0.0],
        texture: None,
    });
    smg.fire(&mut game, &mut tables.actors(), &mut eng);
    100.0 - eng.ent(VICTIM).expect("the victim").health
}

/// The health lost at 500 units with no armor, per hitgroup. The int of `base * mod` at 500
/// units is mp5 26 x 0.84 = 21, tmp 20 x 0.85 = 17, p90 21 x 0.885 = 18, mac10 29 x 0.82 = 23
/// and ump45 30 x 0.82 = 24. The head is x4, the chest x1, and the stomach x1.25 (of the int).
#[test]
fn smg_head_chest_and_stomach_at_500_units_with_no_armor() {
    let rows: [(Smg, f32, f32, f32); 5] = [
        (Smg::Mp5n, 84.0, 21.0, 26.0),
        (Smg::Tmp, 68.0, 17.0, 21.0),
        (Smg::P90, 72.0, 18.0, 22.0),
        (Smg::Mac10, 92.0, 23.0, 28.0),
        (Smg::Ump45, 96.0, 24.0, 30.0),
    ];
    for (smg, head, chest, stomach) in rows {
        assert_eq!(health_lost(smg, 500.0, HITGROUP_HEAD), head, "{smg:?} head");
        assert_eq!(
            health_lost(smg, 500.0, HITGROUP_CHEST),
            chest,
            "{smg:?} chest"
        );
        assert_eq!(
            health_lost(smg, 500.0, HITGROUP_STOMACH),
            stomach,
            "{smg:?} stomach"
        );
    }
}
